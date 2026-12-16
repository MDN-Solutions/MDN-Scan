//! Godot binding: class `MdnDatabase` (RefCounted).
//!
//! # Result convention (all fallible methods)
//!
//! Every method that can fail returns a Godot `Dictionary`:
//!
//! - success: `{"ok": true, "value": <payload>}`
//! - failure: `{"ok": false, "error": "<code>", "message": "<texto pt-BR>"}`
//!
//! `error` is a stable code (`not_open`, `invalid_argument`, `invalid_plate`,
//! `invalid_vin`, `duplicate_plate`, `duplicate_vin`, `not_found`,
//! `inspection_not_in_progress`, `invalid_json`, `io`, `report`, `database`,
//! ... see `DataError::code`); `message` can be shown to the user as is.
//! Pure helpers that cannot fail (`normalize_plate`, `display_plate`,
//! `default_path`, `is_open`, ...) return plain values.
//!
//! Timestamps are `int` Unix milliseconds (UTC); every timestamp also has a
//! `*_text` key preformatted in pt-BR with the workshop's UTC offset. Missing
//! optional values are `null`. Methods are synchronous and never panic.
//!
//! Paths may be absolute or `user://` / `res://` (resolved with
//! `ProjectSettings.globalize_path`).

use godot::classes::ProjectSettings;
use godot::prelude::*;

use crate::db::{Database, now_ms};
use crate::error::DataError;
use crate::format::{format_datetime_pt, format_decimal_pt, format_thousands, format_time_pt};
use crate::model::{
    Dtc, EcuInfo, Fuel, Inspection, InspectionDetail, InspectionUpdate, NewInspection, Reading,
    Vehicle, VehicleInput, Workshop, ecu_info_label,
};
use crate::report::write_inspection_report;
use crate::scan_json::{parse_readings_json, parse_scan_json};
use crate::validate::{display_plate, normalize_plate, normalize_vin};

/// GDExtension entry point (`entry_symbol` in `mdn_data.gdextension`).
struct MdnDataExtension;

// SAFETY: required by gdext to opt into its safety model; this library only
// registers `MdnDatabase` and uses no thread-unsafe Godot APIs.
#[gdextension(entry_symbol = mdn_data_library_init)]
unsafe impl ExtensionLibrary for MdnDataExtension {}

/// Default database location.
const DEFAULT_PATH: &str = "user://mdn_scan.db";
/// Default `search_vehicles` limit when `limit <= 0`.
const DEFAULT_LIMIT: u32 = 100;

// ------------------------------------------------------------ results --

fn ok(value: Variant) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("ok", true);
    d.set("value", value);
    d
}

fn fail(code: &str, message: &str) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("ok", false);
    d.set("error", code);
    d.set("message", message);
    d
}

fn fail_data(e: &DataError) -> VarDictionary {
    fail(e.code(), &e.message_pt())
}

/// Invalid argument coming from GDScript.
struct ArgError(String);

impl From<ArgError> for VarDictionary {
    fn from(e: ArgError) -> Self {
        fail("invalid_argument", &e.0)
    }
}

fn not_open() -> VarDictionary {
    fail(
        "not_open",
        "O banco de dados não está aberto. Chame open() primeiro.",
    )
}

fn opt<T: ToGodot>(value: Option<T>) -> Variant {
    value.map_or_else(Variant::nil, |v| v.to_variant())
}

fn bad_field(key: &str) -> ArgError {
    ArgError(format!("Campo \"{key}\" com valor inválido."))
}

// ------------------------------------------------------- input reading --

/// String field: missing/null -> `None`; numbers are converted to text.
fn field_str(d: &VarDictionary, key: &str) -> Result<Option<String>, ArgError> {
    let Some(v) = d.get(key) else { return Ok(None) };
    match v.get_type() {
        VariantType::NIL => Ok(None),
        VariantType::STRING | VariantType::STRING_NAME | VariantType::INT | VariantType::FLOAT => {
            Ok(Some(v.stringify().to_string()))
        }
        _ => Err(bad_field(key)),
    }
}

/// Integer field: missing/null/empty text -> `None`.
fn field_int(d: &VarDictionary, key: &str) -> Result<Option<i64>, ArgError> {
    let Some(v) = d.get(key) else { return Ok(None) };
    match v.get_type() {
        VariantType::NIL => Ok(None),
        VariantType::INT => v.try_to::<i64>().map(Some).map_err(|_| bad_field(key)),
        VariantType::FLOAT => {
            let f = v.try_to::<f64>().map_err(|_| bad_field(key))?;
            if f.fract() == 0.0 && f.abs() < 9.0e15 {
                // Exact: integral and within the f64 integer range.
                Ok(Some(f as i64))
            } else {
                Err(bad_field(key))
            }
        }
        VariantType::STRING | VariantType::STRING_NAME => {
            let s = v.stringify().to_string();
            let s = s.trim();
            if s.is_empty() {
                Ok(None)
            } else {
                s.parse().map(Some).map_err(|_| bad_field(key))
            }
        }
        _ => Err(bad_field(key)),
    }
}

fn field_bool(d: &VarDictionary, key: &str) -> Result<Option<bool>, ArgError> {
    let Some(v) = d.get(key) else { return Ok(None) };
    match v.get_type() {
        VariantType::NIL => Ok(None),
        VariantType::BOOL => v.try_to::<bool>().map(Some).map_err(|_| bad_field(key)),
        _ => Err(bad_field(key)),
    }
}

fn field_u32(d: &VarDictionary, key: &str) -> Result<Option<u32>, ArgError> {
    field_int(d, key)?
        .map(|v| u32::try_from(v).map_err(|_| bad_field(key)))
        .transpose()
}

/// Replaces `target` when the key is present (null clears it).
fn merge_str(d: &VarDictionary, key: &str, target: &mut String) -> Result<(), ArgError> {
    if d.contains_key(key) {
        *target = field_str(d, key)?.unwrap_or_default();
    }
    Ok(())
}

fn merge_opt_str(
    d: &VarDictionary,
    key: &str,
    target: &mut Option<String>,
) -> Result<(), ArgError> {
    if d.contains_key(key) {
        *target = field_str(d, key)?.filter(|s| !s.trim().is_empty());
    }
    Ok(())
}

fn merge_vehicle(d: &VarDictionary, v: &mut VehicleInput) -> Result<(), ArgError> {
    merge_str(d, "plate", &mut v.plate)?;
    merge_opt_str(d, "vin", &mut v.vin)?;
    merge_str(d, "make", &mut v.make)?;
    merge_str(d, "model", &mut v.model)?;
    if d.contains_key("model_year") {
        v.model_year = field_int(d, "model_year")?
            .filter(|y| *y != 0)
            .map(|y| u16::try_from(y).map_err(|_| bad_field("model_year")))
            .transpose()?;
    }
    merge_str(d, "engine", &mut v.engine)?;
    if d.contains_key("fuel") {
        v.fuel = match field_str(d, "fuel")?.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(key) => Some(Fuel::parse(key).map_err(|_| bad_field("fuel"))?),
        };
    }
    merge_str(d, "color", &mut v.color)?;
    merge_str(d, "owner_name", &mut v.owner_name)?;
    merge_str(d, "owner_phone", &mut v.owner_phone)?;
    merge_str(d, "notes", &mut v.notes)?;
    Ok(())
}

fn vehicle_input(v: &Vehicle) -> VehicleInput {
    VehicleInput {
        plate: v.plate.clone(),
        vin: v.vin.clone(),
        make: v.make.clone(),
        model: v.model.clone(),
        model_year: v.model_year,
        engine: v.engine.clone(),
        fuel: v.fuel,
        color: v.color.clone(),
        owner_name: v.owner_name.clone(),
        owner_phone: v.owner_phone.clone(),
        notes: v.notes.clone(),
    }
}

// ------------------------------------------------------ output shapes --

fn workshop_dict(w: &Workshop) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("name", w.name.as_str());
    d.set("address", w.address.as_str());
    d.set("phone", w.phone.as_str());
    d.set("technician_name", w.technician_name.as_str());
    d.set("utc_offset_minutes", w.utc_offset_minutes);
    d
}

fn vehicle_dict(v: &Vehicle, tz: i32) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("id", v.id);
    d.set("plate", v.plate.as_str());
    d.set("plate_display", display_plate(&v.plate).as_str());
    d.set("vin", opt(v.vin.as_deref()));
    d.set("make", v.make.as_str());
    d.set("model", v.model.as_str());
    d.set("model_year", opt(v.model_year.map(i64::from)));
    d.set("engine", v.engine.as_str());
    d.set("fuel", opt(v.fuel.map(Fuel::as_str)));
    d.set("fuel_label", v.fuel.map_or("", Fuel::label_pt));
    d.set("color", v.color.as_str());
    d.set("owner_name", v.owner_name.as_str());
    d.set("owner_phone", v.owner_phone.as_str());
    d.set("notes", v.notes.as_str());
    d.set("created_at", v.created_at);
    d.set(
        "created_at_text",
        format_datetime_pt(v.created_at, tz).as_str(),
    );
    d.set("updated_at", v.updated_at);
    d.set(
        "updated_at_text",
        format_datetime_pt(v.updated_at, tz).as_str(),
    );
    d
}

fn inspection_dict(i: &Inspection, tz: i32) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("id", i.id);
    d.set("vehicle_id", i.vehicle_id);
    d.set("started_at", i.started_at);
    d.set(
        "started_at_text",
        format_datetime_pt(i.started_at, tz).as_str(),
    );
    d.set("finished_at", opt(i.finished_at));
    d.set(
        "finished_at_text",
        i.finished_at
            .map_or_else(String::new, |t| format_datetime_pt(t, tz))
            .as_str(),
    );
    d.set(
        "odometer_km_reported",
        opt(i.odometer_km_reported.map(i64::from)),
    );
    d.set(
        "odometer_text",
        i.odometer_km_reported
            .map_or_else(String::new, |km| {
                format!("{} km", format_thousands(km.into()))
            })
            .as_str(),
    );
    d.set("adapter_description", i.adapter_description.as_str());
    d.set("adapter_version", i.adapter_version.as_str());
    d.set("transport", i.transport.as_str());
    d.set("protocol", i.protocol.as_str());
    d.set("vin_read_from_ecu", opt(i.vin_read_from_ecu.as_deref()));
    d.set("mil_on", opt(i.mil_on));
    d.set(
        "mil_label",
        match i.mil_on {
            Some(true) => "Acesa",
            Some(false) => "Apagada",
            None => "Não informado",
        },
    );
    d.set("battery_voltage", opt(i.battery_voltage));
    d.set(
        "battery_voltage_text",
        i.battery_voltage
            .map_or_else(String::new, |v| format!("{} V", format_decimal_pt(v)))
            .as_str(),
    );
    d.set(
        "dtc_count_reported",
        opt(i.dtc_count_reported.map(i64::from)),
    );
    d.set("status", i.status.as_str());
    d.set("status_label", i.status.label_pt());
    d.set("notes", i.notes.as_str());
    d
}

fn dtc_dict(x: &Dtc) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("id", x.id);
    d.set("code", x.code.as_str());
    d.set("kind", x.kind.as_str());
    d.set("kind_label", x.kind.label_pt());
    d.set("ecu_address", x.ecu_address.as_str());
    d.set("description", opt(x.description.as_deref()));
    d.set("description_text", x.description_text());
    d.set("origin", x.origin.as_str());
    d.set("origin_label", x.origin.label_pt());
    d
}

fn reading_dict(r: &Reading, tz: i32) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("id", r.id);
    d.set("captured_at", r.captured_at);
    d.set(
        "captured_at_text",
        format_time_pt(r.captured_at, tz).as_str(),
    );
    d.set("ecu_address", r.ecu_address.as_str());
    d.set("service", i64::from(r.service));
    d.set("pid", i64::from(r.pid));
    d.set("name", r.name.as_str());
    d.set("value", opt(r.value));
    let text = r.text_value.as_deref().filter(|t| !t.trim().is_empty());
    let value_text = match (r.value, text) {
        (Some(v), Some(t)) => format!("{} ({t})", format_decimal_pt(v)),
        (Some(v), None) => format_decimal_pt(v),
        (None, Some(t)) => t.to_owned(),
        (None, None) => String::new(),
    };
    d.set("value_text", value_text.as_str());
    d.set("text_value", opt(r.text_value.as_deref()));
    d.set("unit", r.unit.as_str());
    d.set("raw_hex", r.raw_hex.as_str());
    d
}

fn ecu_info_dict(e: &EcuInfo) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("id", e.id);
    d.set("ecu_address", e.ecu_address.as_str());
    d.set("key", e.key.as_str());
    d.set("key_label", ecu_info_label(&e.key));
    d.set("value", e.value.as_str());
    d.set("raw_hex", e.raw_hex.as_str());
    d
}

fn detail_dict(x: &InspectionDetail, tz: i32) -> VarDictionary {
    let mut d = VarDictionary::new();
    d.set("inspection", inspection_dict(&x.inspection, tz));
    d.set("vehicle", vehicle_dict(&x.vehicle, tz));
    let mut dtcs = Array::<VarDictionary>::new();
    for item in &x.dtcs {
        dtcs.push(&dtc_dict(item));
    }
    d.set("dtcs", dtcs);
    let mut readings = Array::<VarDictionary>::new();
    for item in &x.readings {
        readings.push(&reading_dict(item, tz));
    }
    d.set("readings", readings);
    let mut ecu = Array::<VarDictionary>::new();
    for item in &x.ecu_info {
        ecu.push(&ecu_info_dict(item));
    }
    d.set("ecu_info", ecu);
    let mut warnings = PackedStringArray::new();
    for w in &x.warnings {
        warnings.push(w.as_str());
    }
    d.set("warnings", warnings);
    let comparison = x.vin_comparison();
    d.set("vin_comparison", comparison.as_str());
    d.set("vin_comparison_label", comparison.label_pt());
    d
}

/// Resolves `user://`/`res://` paths to absolute file system paths.
fn resolve_path(path: &GString) -> String {
    let text = path.to_string();
    if text.starts_with("user://") || text.starts_with("res://") {
        ProjectSettings::singleton()
            .globalize_path(path)
            .to_string()
    } else {
        text
    }
}

// -------------------------------------------------------------- class --

/// Local database of workshop, vehicles and inspections (SQLite).
#[derive(Debug, GodotClass)]
#[class(base = RefCounted, init)]
pub struct MdnDatabase {
    db: Option<Database>,
}

impl MdnDatabase {
    /// Runs `f` with the open database, converting errors to the result
    /// convention.
    fn with_db<T>(
        &mut self,
        f: impl FnOnce(&mut Database) -> Result<T, VarDictionary>,
        map: impl FnOnce(T, i32) -> Variant,
    ) -> VarDictionary {
        let Some(db) = self.db.as_mut() else {
            return not_open();
        };
        match f(db) {
            Ok(value) => {
                let tz = db
                    .workshop()
                    .map_or(Workshop::default().utc_offset_minutes, |w| {
                        w.utc_offset_minutes
                    });
                ok(map(value, tz))
            }
            Err(e) => e,
        }
    }
}

/// `?` helper: converts a data error into the failure dictionary.
fn data<T>(r: crate::Result<T>) -> Result<T, VarDictionary> {
    r.map_err(|e| fail_data(&e))
}

#[godot_api]
impl MdnDatabase {
    /// Default database path, `user://mdn_scan.db`, resolved to an absolute
    /// path.
    #[func]
    fn default_path() -> GString {
        GString::from(resolve_path(&GString::from(DEFAULT_PATH)).as_str())
    }

    /// Version of the data library.
    #[func]
    fn version() -> GString {
        GString::from(crate::version())
    }

    /// Opens (creating and migrating) the database. Value:
    /// `{"path": String, "schema_version": int}`.
    #[func]
    fn open(&mut self, path: GString) -> VarDictionary {
        let path = resolve_path(&path);
        if let Some(parent) = std::path::Path::new(&path).parent()
            && !parent.as_os_str().is_empty()
            && let Err(source) = std::fs::create_dir_all(parent)
        {
            return fail_data(&DataError::Io {
                path: parent.to_owned(),
                source,
            });
        }
        match Database::open(&path).and_then(|db| db.schema_version().map(|v| (db, v))) {
            Ok((db, version)) => {
                self.db = Some(db);
                let mut d = VarDictionary::new();
                d.set("path", path.as_str());
                d.set("schema_version", version);
                ok(d.to_variant())
            }
            Err(e) => fail_data(&e),
        }
    }

    /// Closes the database (also closed when the object is freed).
    #[func]
    fn close(&mut self) {
        self.db = None;
    }

    #[func]
    fn is_open(&self) -> bool {
        self.db.is_some()
    }

    /// Value: workshop dictionary.
    #[func]
    fn workshop(&mut self) -> VarDictionary {
        self.with_db(
            |db| data(db.workshop()),
            |w, _| workshop_dict(&w).to_variant(),
        )
    }

    /// Saves the keys present in `data` (`name`, `address`, `phone`,
    /// `technician_name`, `utc_offset_minutes`); missing keys keep their
    /// value. Value: workshop dictionary.
    #[func]
    fn save_workshop(&mut self, data_in: VarDictionary) -> VarDictionary {
        self.with_db(
            |db| {
                let mut w = data(db.workshop())?;
                merge_str(&data_in, "name", &mut w.name)?;
                merge_str(&data_in, "address", &mut w.address)?;
                merge_str(&data_in, "phone", &mut w.phone)?;
                merge_str(&data_in, "technician_name", &mut w.technician_name)?;
                if let Some(offset) = field_int(&data_in, "utc_offset_minutes")? {
                    w.utc_offset_minutes =
                        i32::try_from(offset).map_err(|_| bad_field("utc_offset_minutes"))?;
                }
                data(db.save_workshop(&w))?;
                Ok(w)
            },
            |w, _| workshop_dict(&w).to_variant(),
        )
    }

    /// Keys: `plate` (required), `vin`, `make`, `model`, `model_year`,
    /// `engine`, `fuel` (key from `fuel_options()`), `color`, `owner_name`,
    /// `owner_phone`, `notes`. Value: vehicle dictionary.
    #[func]
    fn create_vehicle(&mut self, data_in: VarDictionary) -> VarDictionary {
        self.with_db(
            |db| {
                let mut input = VehicleInput::default();
                merge_vehicle(&data_in, &mut input)?;
                data(db.create_vehicle(&input))
            },
            |v, tz| vehicle_dict(&v, tz).to_variant(),
        )
    }

    /// Updates the keys present in `data` (same keys as `create_vehicle`;
    /// missing keys keep their value). Value: vehicle dictionary.
    #[func]
    fn update_vehicle(&mut self, id: i64, data_in: VarDictionary) -> VarDictionary {
        self.with_db(
            |db| {
                let mut input = vehicle_input(&data(db.vehicle(id))?);
                merge_vehicle(&data_in, &mut input)?;
                data(db.update_vehicle(id, &input))
            },
            |v, tz| vehicle_dict(&v, tz).to_variant(),
        )
    }

    /// Value: vehicle dictionary.
    #[func]
    fn get_vehicle(&mut self, id: i64) -> VarDictionary {
        self.with_db(
            |db| data(db.vehicle(id)),
            |v, tz| vehicle_dict(&v, tz).to_variant(),
        )
    }

    /// Value: vehicle dictionary, or `null` when the plate is not registered.
    #[func]
    fn find_vehicle_by_plate(&mut self, plate: GString) -> VarDictionary {
        let plate = plate.to_string();
        self.with_db(
            |db| data(db.vehicle_by_plate(&plate)),
            |v, tz| opt(v.map(|v| vehicle_dict(&v, tz))),
        )
    }

    /// Partial, case/accent-insensitive search by plate, VIN, owner, make
    /// or model; empty query lists all. `limit <= 0` means 100. Value:
    /// `Array[VarDictionary]` of vehicles, most recently updated first.
    #[func]
    fn search_vehicles(&mut self, query: GString, limit: i64) -> VarDictionary {
        let query = query.to_string();
        let limit = u32::try_from(limit)
            .ok()
            .filter(|l| *l > 0)
            .unwrap_or(DEFAULT_LIMIT);
        self.with_db(
            |db| data(db.search_vehicles(&query, limit)),
            |list, tz| {
                let mut out = Array::<VarDictionary>::new();
                for v in &list {
                    out.push(&vehicle_dict(v, tz));
                }
                out.to_variant()
            },
        )
    }

    /// Deletes the vehicle and its whole inspection history. Value: `true`.
    #[func]
    fn delete_vehicle(&mut self, id: i64) -> VarDictionary {
        self.with_db(|db| data(db.delete_vehicle(id)), |(), _| true.to_variant())
    }

    /// Starts an inspection. Optional keys: `odometer_km_reported`, `notes`,
    /// `adapter_description`, `adapter_version`, `protocol`. Value: the new
    /// inspection id (`int`).
    #[func]
    fn start_inspection(&mut self, vehicle_id: i64, data_in: VarDictionary) -> VarDictionary {
        self.with_db(
            |db| {
                let new = NewInspection {
                    vehicle_id,
                    odometer_km_reported: field_u32(&data_in, "odometer_km_reported")?,
                    adapter_description: field_str(&data_in, "adapter_description")?
                        .unwrap_or_default(),
                    adapter_version: field_str(&data_in, "adapter_version")?.unwrap_or_default(),
                    protocol: field_str(&data_in, "protocol")?.unwrap_or_default(),
                    notes: field_str(&data_in, "notes")?.unwrap_or_default(),
                };
                data(db.start_inspection(&new))
            },
            |i, _| i.id.to_variant(),
        )
    }

    /// Updates an in-progress inspection with the keys present in `data`:
    /// `odometer_km_reported`, `protocol`, `vin_read_from_ecu`, `mil_on`,
    /// `notes`. Value: inspection dictionary.
    #[func]
    fn update_inspection(&mut self, id: i64, data_in: VarDictionary) -> VarDictionary {
        self.with_db(
            |db| {
                let current = data(db.inspection(id))?;
                let mut u = InspectionUpdate {
                    odometer_km_reported: current.odometer_km_reported,
                    protocol: current.protocol,
                    vin_read_from_ecu: current.vin_read_from_ecu,
                    mil_on: current.mil_on,
                    notes: current.notes,
                };
                if data_in.contains_key("odometer_km_reported") {
                    u.odometer_km_reported = field_u32(&data_in, "odometer_km_reported")?;
                }
                merge_str(&data_in, "protocol", &mut u.protocol)?;
                merge_opt_str(&data_in, "vin_read_from_ecu", &mut u.vin_read_from_ecu)?;
                if data_in.contains_key("mil_on") {
                    u.mil_on = field_bool(&data_in, "mil_on")?;
                }
                merge_str(&data_in, "notes", &mut u.notes)?;
                data(db.update_inspection(id, &u))
            },
            |i, tz| inspection_dict(&i, tz).to_variant(),
        )
    }

    /// Stores a `ScanReport` JSON from the diagnostic core in the
    /// inspection, in one transaction (nothing is stored on error). Value:
    /// `{"dtcs": int, "readings": int, "ecu_info": int, "warnings": int}`
    /// (rows inserted; repeated DTCs are skipped).
    #[func]
    fn import_scan_json(&mut self, inspection_id: i64, json: GString) -> VarDictionary {
        let json = json.to_string();
        self.with_db(
            |db| {
                let scan = data(parse_scan_json(&json, now_ms()))?;
                data(db.import_scan(inspection_id, &scan))
            },
            |s, _| {
                let mut d = VarDictionary::new();
                d.set("dtcs", i64::try_from(s.dtcs).unwrap_or(i64::MAX));
                d.set("readings", i64::try_from(s.readings).unwrap_or(i64::MAX));
                d.set("ecu_info", i64::try_from(s.ecu_info).unwrap_or(i64::MAX));
                d.set("warnings", i64::try_from(s.warnings).unwrap_or(i64::MAX));
                d.to_variant()
            },
        )
    }

    /// Stores a JSON array of readings (same objects as the scan's
    /// `readings`; optional `captured_at` in Unix ms, default now). Value:
    /// number of readings stored.
    #[func]
    fn add_live_readings_json(&mut self, inspection_id: i64, json: GString) -> VarDictionary {
        let json = json.to_string();
        self.with_db(
            |db| {
                let readings = data(parse_readings_json(&json, now_ms()))?;
                data(db.add_readings(inspection_id, &readings))
            },
            |n, _| i64::try_from(n).unwrap_or(i64::MAX).to_variant(),
        )
    }

    /// Value: inspection dictionary (status `completed`).
    #[func]
    fn finish_inspection(&mut self, id: i64) -> VarDictionary {
        self.with_db(
            |db| data(db.finish_inspection(id)),
            |i, tz| inspection_dict(&i, tz).to_variant(),
        )
    }

    /// Value: inspection dictionary (status `aborted`).
    #[func]
    fn abort_inspection(&mut self, id: i64) -> VarDictionary {
        self.with_db(
            |db| data(db.abort_inspection(id)),
            |i, tz| inspection_dict(&i, tz).to_variant(),
        )
    }

    /// Allowed in any status. Value: `true`.
    #[func]
    fn set_inspection_notes(&mut self, id: i64, text: GString) -> VarDictionary {
        let text = text.to_string();
        self.with_db(
            |db| data(db.set_inspection_notes(id, &text)),
            |(), _| true.to_variant(),
        )
    }

    /// Deletes an inspection and its data. Value: `true`.
    #[func]
    fn delete_inspection(&mut self, id: i64) -> VarDictionary {
        self.with_db(
            |db| data(db.delete_inspection(id)),
            |(), _| true.to_variant(),
        )
    }

    /// History, newest first. Value: `Array[VarDictionary]` of inspection
    /// dictionaries with an extra `dtc_count` key.
    #[func]
    fn list_inspections(&mut self, vehicle_id: i64) -> VarDictionary {
        self.with_db(
            |db| data(db.list_inspections(vehicle_id)),
            |list, tz| {
                let mut out = Array::<VarDictionary>::new();
                for s in &list {
                    let mut d = inspection_dict(&s.inspection, tz);
                    d.set("dtc_count", i64::from(s.dtc_count));
                    out.push(&d);
                }
                out.to_variant()
            },
        )
    }

    /// Value: `{"inspection", "vehicle", "dtcs", "readings", "ecu_info",
    /// "warnings", "vin_comparison", "vin_comparison_label"}`.
    #[func]
    fn inspection_detail(&mut self, id: i64) -> VarDictionary {
        self.with_db(
            |db| data(db.inspection_detail(id)),
            |x, tz| detail_dict(&x, tz).to_variant(),
        )
    }

    /// Writes the PDF report. Value: absolute path written.
    #[func]
    fn export_report_pdf(&mut self, inspection_id: i64, path: GString) -> VarDictionary {
        let path = resolve_path(&path);
        self.with_db(
            |db| {
                let detail = data(db.inspection_detail(inspection_id))?;
                let workshop = data(db.workshop())?;
                data(write_inspection_report(&detail, &workshop, &path))
            },
            |(), _| path.to_variant(),
        )
    }

    /// Consistent copy of the database (SQLite online backup). Value:
    /// absolute path written.
    #[func]
    fn backup_to(&mut self, path: GString) -> VarDictionary {
        let path = resolve_path(&path);
        self.with_db(|db| data(db.backup_to(&path)), |(), _| path.to_variant())
    }

    /// Exports everything to a new single file (never overwrites) and
    /// records the date for the reminder. Value: absolute path written.
    #[func]
    fn export_backup(&mut self, path: GString) -> VarDictionary {
        let path = resolve_path(&path);
        self.with_db(
            |db| data(db.export_backup(&path, crate::now_ms())),
            |(), _| path.to_variant(),
        )
    }

    /// Replaces ALL data with a backup, after validating it; the current
    /// data is first saved to `previous_data` (a new file). Ask the user to
    /// confirm before calling. Value: `{"source_schema_version": int,
    /// "vehicles": int, "inspections": int, "previous_data": String}`.
    #[func]
    fn import_backup(&mut self, path: GString, previous_data: GString) -> VarDictionary {
        let path = resolve_path(&path);
        let previous = resolve_path(&previous_data);
        self.with_db(
            |db| data(db.import_backup(&path, &previous, crate::now_ms())),
            |done, _| {
                let mut d = VarDictionary::new();
                d.set("source_schema_version", done.source_version);
                d.set("vehicles", done.vehicles);
                d.set("inspections", done.inspections);
                d.set("previous_data", previous.as_str());
                d.to_variant()
            },
        )
    }

    /// Value: `{"last_backup_at": int or null, "reminder_days": int,
    /// "due": bool, "reminder_text": String or null, "remap_files": int}`.
    /// Calibration files (`remap_files` of them) are not in the backup.
    #[func]
    fn backup_status(&mut self) -> VarDictionary {
        self.with_db(
            |db| data(db.backup_status(crate::now_ms())),
            |s, tz| {
                let mut d = VarDictionary::new();
                d.set("last_backup_at", opt(s.last_backup_at));
                d.set("reminder_days", i64::from(s.reminder_days));
                d.set("due", s.due);
                d.set(
                    "reminder_text",
                    opt(s.reminder_pt(tz).map(|t| GString::from(t.as_str()))),
                );
                d.set("remap_files", s.remap_files);
                d.to_variant()
            },
        )
    }

    /// Days between backup reminders (0 turns them off). Value: null.
    #[func]
    fn set_backup_reminder_days(&mut self, days: i64) -> VarDictionary {
        // Out of range values reach the data layer, which refuses them.
        let days = u16::try_from(days).unwrap_or(u16::MAX);
        self.with_db(
            |db| data(db.set_backup_reminder_days(days)),
            |(), _| Variant::nil(),
        )
    }

    /// Normalized plate (`ABC1234`/`ABC1D23`), or `""` when invalid.
    #[func]
    fn normalize_plate(text: GString) -> GString {
        GString::from(
            normalize_plate(&text.to_string())
                .unwrap_or_default()
                .as_str(),
        )
    }

    /// Plate for display (`ABC-1234` / `ABC1D23`), or `""` when invalid.
    #[func]
    fn display_plate(text: GString) -> GString {
        GString::from(
            normalize_plate(&text.to_string())
                .map(|p| display_plate(&p))
                .unwrap_or_default()
                .as_str(),
        )
    }

    /// Normalized VIN, or `""` when invalid.
    #[func]
    fn normalize_vin(text: GString) -> GString {
        GString::from(
            normalize_vin(&text.to_string())
                .unwrap_or_default()
                .as_str(),
        )
    }

    /// `Array[VarDictionary]` of `{"key": String, "label": String}` for the fuel
    /// selector.
    #[func]
    fn fuel_options() -> Array<VarDictionary> {
        let mut out = Array::<VarDictionary>::new();
        for f in Fuel::ALL {
            let mut d = VarDictionary::new();
            d.set("key", f.as_str());
            d.set("label", f.label_pt());
            out.push(&d);
        }
        out
    }
}
