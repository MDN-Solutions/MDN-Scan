//! mdn-scan-km: mileage (odometer) integrity commands on the local database.
//!
//! Normally run through `mdn-scan km <command>` (the C++ CLI forwards to this
//! program, installed next to it). It only reads and appends to the local
//! SQLite file: no network, no vehicle access, and stored values are never
//! edited.

use std::process::ExitCode;

use ext_data::mileage::{
    DEFAULT_TOLERANCE_KM, DistanceUnit, MileageAnalysis, MileageHistory, MileageImportSummary,
    MileageObservation, MileageQuantity, MileageSource, NewMileageObservation,
    parse_obd_mileage_json,
};
use ext_data::terminal::single_line;
use ext_data::{
    DataError, Database, Fuel, Vehicle, VehicleInput, display_plate, format_datetime_pt,
    format_thousands, now_ms, parse_iso8601, write_mileage_report,
};
// Everything printed goes through `ext_data::terminal` (text from files may
// carry terminal control sequences).
use ext_data::{safe_eprintln as eprintln, safe_println as println};
use serde_json::{Value, json};

const USAGE: &str = "\
Uso: mdn-scan km <comando> --db <arquivo> [opções]

Integridade de quilometragem (somente leitura do veículo; os registros
gravados nunca são alterados).

Comandos:
  init                                 Cria o banco (e a pasta) se não existir e o
                                       atualiza; nunca apaga nem substitui dados
  vehicle add  --plate <placa> [dados] Cadastra um veículo
  vehicle list [--search <texto>]      Lista os veículos (busca por placa, VIN,
                                       proprietário, marca ou modelo)
  vehicle edit --vehicle-id <n> [dados]
                                       Corrige o cadastro: só muda o que for informado
  history  --vehicle-id <n>            Histórico de quilometragem com origem e data
  analyze  --vehicle-id <n> [--save]   Analisa o histórico (--save grava a análise)
  add      --vehicle-id <n> --km <valor> --date <data> [--unit km|mi]
           [--source manual|historical] [--origin <texto>] [--reference <doc>]
           [--notes <texto>] [--vin <VIN>]
                                       Lança um valor informado ou de documento
  import   --inspection <n>            Importa o odômetro e as leituras OBD de uma inspeção
  import   --vehicle-id <n> --obd <arquivo.json>
                                       Importa uma leitura de `mdn-scan km read`
  report   --vehicle-id <n> --output <arquivo.pdf>
                                       Grava a análise e gera o relatório PDF
  backup export --output <arquivo.db>  Copia todo o banco para um único arquivo novo
  backup import --input <arquivo.db> --yes
                                       Troca TODOS os dados pelos do backup; o banco
                                       atual é guardado antes em outro arquivo
  backup status [--remind-days <n>]    Data do último backup; muda o intervalo do
                                       lembrete (padrão: 7 dias; 0 desliga)
  read     <conexão>                   (no mdn-scan) Lê 0xA6/0x31/0x21 do veículo

Nos comandos com --vehicle-id, exceto vehicle edit, pode-se usar --plate <placa>.

Dados do veículo:
  --plate <placa>  --vin <VIN>  --make <marca>  --model <modelo>  --year <ano modelo>
  --engine <motor>  --color <cor>  --owner <nome>  --phone <telefone>  --notes <texto>
  --fuel gasoline|ethanol|flex|diesel|cng|electric|hybrid|other

Opções:
  --db <arquivo>          Banco de dados (ou variável MDN_SCAN_DB)
  --tolerance-km <n>      Tolerância das comparações (padrão: 2 km)
  --json                  Saída em JSON
  --date                  AAAA-MM-DD ou AAAA-MM-DDTHH:MM, no fuso da oficina
";

/// Error of a command: usage errors exit with 2, the others with 1.
enum Failure {
    Usage(String),
    Data(DataError),
    Other(String),
}

impl From<DataError> for Failure {
    fn from(e: DataError) -> Self {
        Self::Data(e)
    }
}

type CmdResult = Result<(), Failure>;

/// Vehicle data given on the command line; `None` means not given.
#[derive(Default)]
struct VehicleArgs {
    plate: Option<String>,
    make: Option<String>,
    model: Option<String>,
    year: Option<u16>,
    engine: Option<String>,
    fuel: Option<Fuel>,
    color: Option<String>,
    owner: Option<String>,
    phone: Option<String>,
}

#[derive(Default)]
struct Args {
    command: String,
    /// Second word of `vehicle add|list|edit` and `backup export|import|status`.
    action: String,
    vehicle: VehicleArgs,
    search: String,
    db: Option<String>,
    vehicle_id: Option<i64>,
    inspection: Option<i64>,
    km: Option<f64>,
    unit: Option<String>,
    date: Option<String>,
    source: Option<String>,
    origin: String,
    reference: String,
    notes: Option<String>,
    vin: Option<String>,
    obd: Option<String>,
    output: Option<String>,
    input: Option<String>,
    remind_days: Option<u16>,
    yes: bool,
    tolerance_km: Option<u32>,
    save: bool,
    json: bool,
}

fn usage(text: impl Into<String>) -> Failure {
    Failure::Usage(text.into())
}

fn parse_args(argv: &[String]) -> Result<Args, Failure> {
    let mut a = Args::default();
    let mut rest = argv.iter();
    while let Some(arg) = rest.next() {
        let mut value = || {
            rest.next()
                .cloned()
                .ok_or_else(|| usage(format!("{arg} precisa de um valor")))
        };
        let number = |text: String| -> Result<i64, Failure> {
            text.parse()
                .map_err(|_| usage(format!("número inválido em {arg}: {text}")))
        };
        match arg.as_str() {
            "--json" => a.json = true,
            "--save" => a.save = true,
            "--yes" => a.yes = true,
            "--db" => a.db = Some(value()?),
            "--vehicle-id" => a.vehicle_id = Some(number(value()?)?),
            "--inspection" => a.inspection = Some(number(value()?)?),
            "--km" => {
                let text = value()?;
                let km = text
                    .replace(',', ".")
                    .parse::<f64>()
                    .map_err(|_| usage(format!("quilometragem inválida: {text}")))?;
                a.km = Some(km);
            }
            "--unit" => a.unit = Some(value()?),
            "--date" => a.date = Some(value()?),
            "--source" => a.source = Some(value()?),
            "--origin" => a.origin = value()?,
            "--reference" => a.reference = value()?,
            "--notes" => a.notes = Some(value()?),
            "--plate" => a.vehicle.plate = Some(value()?),
            "--make" => a.vehicle.make = Some(value()?),
            "--model" => a.vehicle.model = Some(value()?),
            "--year" => {
                let text = value()?;
                a.vehicle.year = Some(
                    text.parse()
                        .map_err(|_| usage(format!("ano inválido: {text}")))?,
                );
            }
            "--engine" => a.vehicle.engine = Some(value()?),
            "--fuel" => {
                let text = value()?;
                a.vehicle.fuel = Some(
                    Fuel::parse(&text)
                        .map_err(|_| usage(format!("combustível inválido: {text}")))?,
                );
            }
            "--color" => a.vehicle.color = Some(value()?),
            "--owner" => a.vehicle.owner = Some(value()?),
            "--phone" => a.vehicle.phone = Some(value()?),
            "--search" => a.search = value()?,
            "--vin" => a.vin = Some(value()?),
            "--obd" => a.obd = Some(value()?),
            "--output" => a.output = Some(value()?),
            "--input" => a.input = Some(value()?),
            "--remind-days" => {
                let text = value()?;
                a.remind_days = Some(
                    text.parse()
                        .map_err(|_| usage(format!("número de dias inválido: {text}")))?,
                );
            }
            "--tolerance-km" => {
                let text = value()?;
                a.tolerance_km = Some(
                    text.parse()
                        .map_err(|_| usage(format!("tolerância inválida: {text}")))?,
                );
            }
            other if !other.starts_with('-') && a.command.is_empty() => {
                a.command = other.to_owned();
            }
            other
                if !other.starts_with('-')
                    && matches!(a.command.as_str(), "vehicle" | "backup")
                    && a.action.is_empty() =>
            {
                a.action = other.to_owned();
            }
            other => return Err(usage(format!("opção desconhecida: {other}"))),
        }
    }
    Ok(a)
}

/// Database path from --db or MDN_SCAN_DB.
fn db_path(a: &Args) -> Result<String, Failure> {
    a.db.clone()
        .or_else(|| std::env::var("MDN_SCAN_DB").ok().filter(|p| !p.is_empty()))
        .ok_or_else(|| usage("informe o banco de dados com --db ou MDN_SCAN_DB"))
}

/// Opens an existing database. Only `init` creates one: for every other
/// command a missing file is almost always a typo, and creating an empty
/// database there would hide it.
fn open_db(a: &Args) -> Result<Database, Failure> {
    let path = db_path(a)?;
    if !std::path::Path::new(&path).exists() {
        return Err(Failure::Other(format!(
            "banco de dados não encontrado: {path}\nPara criar um banco novo, use: \
             mdn-scan km init --db {path}"
        )));
    }
    let db = Database::open(&path)?;
    if a.command != "backup" {
        remind_backup(&db)?;
    }
    Ok(db)
}

/// Periodic reminder, on stderr so it never mixes with the output.
fn remind_backup(db: &Database) -> CmdResult {
    let tz = db.workshop()?.utc_offset_minutes;
    if let Some(text) = db.backup_status(now_ms())?.reminder_pt(tz) {
        eprintln!("Lembrete: {text}. Para fazer: mdn-scan km backup export --output <arquivo.db>");
    }
    Ok(())
}

fn cmd_init(a: &Args) -> CmdResult {
    let path = db_path(a)?;
    let (_db, init) = Database::initialize(&path)?;
    if a.json {
        println!(
            "{}",
            json!({
                "db": path,
                "created": init.created,
                "previous_schema_version": init.previous_version,
                "schema_version": init.version,
            })
        );
        return Ok(());
    }
    let what = if init.created {
        "Banco de dados criado".to_owned()
    } else if init.previous_version < init.version {
        format!(
            "Banco de dados existente atualizado da versão {} para a {}; nenhum registro foi \
             alterado",
            init.previous_version, init.version
        )
    } else {
        "Banco de dados existente já estava atualizado; nada foi alterado".to_owned()
    };
    println!(
        "{what}.\nArquivo: {path}\nVersão do esquema: {}",
        init.version
    );
    Ok(())
}

/// Vehicle chosen with --vehicle-id, --plate or both (which must agree);
/// `None` when neither was given.
fn chosen_vehicle(a: &Args, db: &Database) -> Result<Option<i64>, Failure> {
    let Some(plate) = a.vehicle.plate.as_deref() else {
        return Ok(a.vehicle_id);
    };
    let Some(v) = db.vehicle_by_plate(plate)? else {
        return Err(Failure::Other(format!(
            "nenhum veículo cadastrado com a placa {plate}\nPara cadastrar, use: \
             mdn-scan km vehicle add --plate {plate}"
        )));
    };
    if let Some(id) = a.vehicle_id.filter(|&id| id != v.id) {
        return Err(Failure::Other(format!(
            "a placa {plate} é do veículo nº {}, não do nº {id}",
            v.id
        )));
    }
    Ok(Some(v.id))
}

fn vehicle_id(a: &Args, db: &Database) -> Result<i64, Failure> {
    chosen_vehicle(a, db)?.ok_or_else(|| usage("informe --vehicle-id ou --plate"))
}

fn vehicle_json(v: &Vehicle) -> Value {
    json!({
        "id": v.id,
        "plate": v.plate,
        "vin": v.vin,
        "make": v.make,
        "model": v.model,
        "model_year": v.model_year,
        "engine": v.engine,
        "fuel": v.fuel.map(Fuel::as_str),
        "color": v.color,
        "owner_name": v.owner_name,
        "owner_phone": v.owner_phone,
        "notes": v.notes,
    })
}

/// One line: number, plate, VIN, description and owner.
fn vehicle_line(v: &Vehicle) -> String {
    let mut parts = vec![
        format!("placa {}", display_plate(&v.plate)),
        format!("VIN {}", v.vin.as_deref().unwrap_or("não cadastrado")),
    ];
    let year = v.model_year.map(|y| y.to_string()).unwrap_or_default();
    let description = [v.make.as_str(), v.model.as_str(), year.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    parts.extend(
        [description, v.owner_name.clone()]
            .into_iter()
            .filter(|s| !s.is_empty()),
    );
    format!("Veículo nº {} — {}", v.id, single_line(&parts.join(" — ")))
}

/// `current` with the data given on the command line.
fn with_vehicle_args(current: VehicleInput, a: &Args) -> VehicleInput {
    let v = &a.vehicle;
    let text = |new: &Option<String>, old: String| new.clone().unwrap_or(old);
    VehicleInput {
        plate: text(&v.plate, current.plate),
        vin: a.vin.clone().or(current.vin),
        make: text(&v.make, current.make),
        model: text(&v.model, current.model),
        model_year: v.year.or(current.model_year),
        engine: text(&v.engine, current.engine),
        fuel: v.fuel.or(current.fuel),
        color: text(&v.color, current.color),
        owner_name: text(&v.owner, current.owner_name),
        owner_phone: text(&v.phone, current.owner_phone),
        notes: text(&a.notes, current.notes),
    }
}

fn cmd_vehicle(a: &Args) -> CmdResult {
    let (vehicle, done) = match a.action.as_str() {
        "list" => return cmd_vehicle_list(a),
        "add" => {
            if a.vehicle_id.is_some() {
                return Err(usage(
                    "vehicle add não usa --vehicle-id: o número é automático",
                ));
            }
            if a.vehicle.plate.is_none() {
                return Err(usage("informe --plate"));
            }
            let input = with_vehicle_args(VehicleInput::default(), a);
            (open_db(a)?.create_vehicle(&input)?, "Cadastrado")
        }
        "edit" => {
            let id = a.vehicle_id.ok_or_else(|| usage("informe --vehicle-id"))?;
            let mut db = open_db(a)?;
            let v = db.vehicle(id)?;
            let current = VehicleInput {
                plate: v.plate,
                vin: v.vin,
                make: v.make,
                model: v.model,
                model_year: v.model_year,
                engine: v.engine,
                fuel: v.fuel,
                color: v.color,
                owner_name: v.owner_name,
                owner_phone: v.owner_phone,
                notes: v.notes,
            };
            (
                db.update_vehicle(id, &with_vehicle_args(current, a))?,
                "Atualizado",
            )
        }
        "" => return Err(usage("informe vehicle add, vehicle list ou vehicle edit")),
        other => return Err(usage(format!("comando desconhecido: vehicle {other}"))),
    };
    if a.json {
        println!("{}", vehicle_json(&vehicle));
    } else {
        println!("{done}: {}", vehicle_line(&vehicle));
    }
    Ok(())
}

fn cmd_vehicle_list(a: &Args) -> CmdResult {
    let vehicles = open_db(a)?.search_vehicles(&a.search, u32::MAX)?;
    if a.json {
        println!(
            "{}",
            Value::Array(vehicles.iter().map(vehicle_json).collect())
        );
    } else if vehicles.is_empty() {
        println!("Nenhum veículo encontrado.");
    } else {
        for v in &vehicles {
            println!("{}", vehicle_line(v));
        }
    }
    Ok(())
}

/// `AAAA-MM-DD[THH:MM]` in the workshop's UTC offset.
fn parse_local_date(text: &str, utc_offset_minutes: i32) -> Option<i64> {
    let text = text.trim();
    let (date, time) = match text.split_once(['T', ' ']) {
        Some((d, t)) => (d, t),
        None => (text, "00:00"),
    };
    if date.len() != 10 || time.len() != 5 {
        return None;
    }
    let sign = if utc_offset_minutes < 0 { '-' } else { '+' };
    let abs = utc_offset_minutes.unsigned_abs();
    let iso = format!("{date}T{time}:00{sign}{:02}:{:02}", abs / 60, abs % 60);
    let ts = parse_iso8601(&iso)?;
    // Reject dates such as 2026-02-31 that the parser normalizes.
    let back = format_datetime_pt(ts, utc_offset_minutes);
    let expected = format!(
        "{}/{}/{}",
        date.get(8..10)?,
        date.get(5..7)?,
        date.get(0..4)?
    );
    back.starts_with(&expected).then_some(ts)
}

fn km_text(km: u32) -> String {
    format!("{} km", format_thousands(u64::from(km)))
}

fn observation_json(o: &MileageObservation) -> Value {
    json!({
        "id": o.id,
        "inspection_id": o.inspection_id,
        "source": o.source.as_str(),
        "quantity": o.quantity.as_str(),
        "value": o.value,
        "unit": o.unit.as_str(),
        "km": o.km,
        "observed_at": o.observed_at,
        "recorded_at": o.recorded_at,
        "module": o.module_label(),
        "ecu_address": o.ecu_address,
        "pid": o.pid,
        "vin": o.vin,
        "protocol": o.protocol,
        "origin": o.origin,
        "reference": o.reference,
        "raw_response": o.raw_response,
        "notes": o.notes,
        "import_key": o.import_key,
        "confidence": o.confidence().as_str(),
        "evidence_sha256": o.evidence_sha256,
        "evidence_intact": o.evidence_intact(),
    })
}

fn analysis_json(a: &MileageAnalysis) -> Value {
    json!({
        "id": a.id,
        "vehicle_id": a.vehicle_id,
        "analyzed_at": a.analyzed_at,
        "rules_version": a.rules_version,
        "tolerance_km": a.tolerance_km,
        "classification": a.classification.as_str(),
        "justification": a.justification,
        "latest_km": a.latest_km,
        "latest_observation_id": a.latest_observation_id,
        "observations_used": a.observations_used,
        "observations_excluded": a.observations_excluded.iter().map(|e| json!({
            "observation_id": e.observation_id, "reason": e.reason,
        })).collect::<Vec<_>>(),
        "inconsistencies": a.inconsistencies.iter().map(|i| json!({
            "kind": i.kind.as_str(),
            "observation_ids": i.observation_ids,
            "confidence": i.confidence.as_str(),
            "justification": i.justification,
            "possible_explanations": i.possible_explanations,
        })).collect::<Vec<_>>(),
        "limitations": a.limitations,
    })
}

fn print_history(history: &MileageHistory, tz: i32) {
    let v = &history.vehicle;
    println!(
        "Veículo nº {} — placa {} — VIN {}",
        v.id,
        v.plate,
        v.vin.as_deref().unwrap_or("não cadastrado")
    );
    if history.observations.is_empty() {
        println!("Nenhum registro de quilometragem.");
        return;
    }
    for o in &history.observations {
        let when = o
            .observed_at
            .map_or_else(|| "sem data".to_owned(), |t| format_datetime_pt(t, tz));
        let unit = if o.unit == DistanceUnit::Mi {
            format!(" ({} mi informadas)", o.value)
        } else {
            String::new()
        };
        let altered = if o.evidence_intact() {
            ""
        } else {
            "  [ALTERADO FORA DO APLICATIVO]"
        };
        println!(
            "#{:<5} {when:<17} {:>13}{unit}  {} — {} — {} — confiança {}{altered}",
            o.id,
            km_text(o.km),
            o.quantity.label_pt(),
            o.source.label_pt(),
            o.module_label(),
            o.confidence().label_pt().to_lowercase(),
        );
        if !o.origin.is_empty() || !o.reference.is_empty() {
            println!("        origem: {}  referência: {}", o.origin, o.reference);
        }
    }
}

fn print_analysis(a: &MileageAnalysis, history: &MileageHistory, tz: i32) {
    println!(
        "Análise{} de {} (regras v{}, tolerância {})",
        a.id.map(|id| format!(" nº {id}")).unwrap_or_default(),
        format_datetime_pt(a.analyzed_at, tz),
        a.rules_version,
        km_text(a.tolerance_km)
    );
    println!(
        "Classificação: {} ({})",
        a.classification.label_pt(),
        a.classification.as_str()
    );
    match (a.latest_km, a.latest_observation_id) {
        (Some(km), Some(id)) => println!("Última quilometragem: {} (registro #{id})", km_text(km)),
        _ => println!("Última quilometragem: nenhum registro com data"),
    }
    let sources: std::collections::BTreeSet<&str> = history
        .observations
        .iter()
        .map(|o| o.source.label_pt())
        .collect();
    println!(
        "Registros: {} no histórico, {} comparados; fontes: {}",
        history.observations.len(),
        a.observations_used.len(),
        if sources.is_empty() {
            "nenhuma".to_owned()
        } else {
            sources.into_iter().collect::<Vec<_>>().join(", ")
        }
    );
    println!("\nJustificativa: {}", a.justification);
    if !a.inconsistencies.is_empty() {
        println!("\nInconsistências:");
        for i in &a.inconsistencies {
            println!(
                "  - {} (registros {:?}, confiança {}): {}",
                i.kind.label_pt(),
                i.observation_ids,
                i.confidence.label_pt().to_lowercase(),
                i.justification
            );
            if !i.possible_explanations.is_empty() {
                println!(
                    "    possíveis explicações: {}",
                    i.possible_explanations.join("; ")
                );
            }
        }
    }
    if !a.observations_excluded.is_empty() {
        println!("\nFora da comparação:");
        for e in &a.observations_excluded {
            println!("  - #{}: {}", e.observation_id, e.reason);
        }
    }
    println!("\nLimitações:");
    for l in &a.limitations {
        println!("  - {l}");
    }
}

fn print_import(summary: &MileageImportSummary, json_out: bool) {
    if json_out {
        println!(
            "{}",
            json!({
                "inserted": summary.inserted,
                "already_imported": summary.already_imported,
                "rejected": summary.rejected,
            })
        );
        return;
    }
    println!(
        "{} registro(s) importado(s){}; {} já importado(s) antes.",
        summary.inserted.len(),
        if summary.inserted.is_empty() {
            String::new()
        } else {
            format!(
                " (#{})",
                summary
                    .inserted
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", #")
            )
        },
        summary.already_imported
    );
    for r in &summary.rejected {
        println!("Rejeitado: {}", single_line(r));
    }
}

fn cmd_history(a: &Args) -> CmdResult {
    let db = open_db(a)?;
    let history = db.mileage_history(vehicle_id(a, &db)?)?;
    if a.json {
        let rows: Vec<Value> = history.observations.iter().map(observation_json).collect();
        println!(
            "{}",
            json!({ "vehicle_id": history.vehicle.id, "observations": rows })
        );
    } else {
        print_history(&history, db.workshop()?.utc_offset_minutes);
    }
    Ok(())
}

fn cmd_analyze(a: &Args) -> CmdResult {
    let mut db = open_db(a)?;
    let id = vehicle_id(a, &db)?;
    let mut analysis =
        db.analyze_mileage(id, a.tolerance_km.unwrap_or(DEFAULT_TOLERANCE_KM), now_ms())?;
    if a.save {
        analysis = db.save_mileage_analysis(&analysis)?;
    }
    if a.json {
        println!("{}", analysis_json(&analysis));
    } else {
        let history = db.mileage_history(id)?;
        print_analysis(&analysis, &history, db.workshop()?.utc_offset_minutes);
    }
    Ok(())
}

fn cmd_add(a: &Args) -> CmdResult {
    let mut db = open_db(a)?;
    let tz = db.workshop()?.utc_offset_minutes;
    let km = a.km.ok_or_else(|| usage("informe --km"))?;
    let date = a
        .date
        .as_deref()
        .ok_or_else(|| usage("informe --date (um valor sem data não entra na cronologia)"))?;
    let observed_at = parse_local_date(date, tz).ok_or_else(|| {
        usage(format!(
            "data inválida: {date} (use AAAA-MM-DD ou AAAA-MM-DDTHH:MM)"
        ))
    })?;
    let unit = match a.unit.as_deref().unwrap_or("km") {
        "km" => DistanceUnit::Km,
        "mi" => DistanceUnit::Mi,
        other => return Err(usage(format!("unidade inválida: {other} (km ou mi)"))),
    };
    let source = match a.source.as_deref().unwrap_or("manual") {
        "manual" => MileageSource::Manual,
        "historical" => MileageSource::HistoricalRecord,
        other => {
            return Err(usage(format!(
                "fonte inválida para lançamento: {other} (manual ou historical; leituras \
                 eletrônicas e de inspeção entram por import)"
            )));
        }
    };
    let vehicle = vehicle_id(a, &db)?;
    let o = db.add_mileage_observation(&NewMileageObservation {
        vehicle_id: vehicle,
        inspection_id: None,
        source,
        quantity: MileageQuantity::Odometer,
        value: km,
        unit,
        observed_at: Some(observed_at),
        module: String::new(),
        ecu_address: String::new(),
        service: None,
        pid: None,
        vin: a.vin.clone(),
        protocol: String::new(),
        origin: a.origin.clone(),
        raw_response: String::new(),
        reference: a.reference.clone(),
        notes: a.notes.clone().unwrap_or_default(),
    })?;
    if a.json {
        println!("{}", observation_json(&o));
    } else {
        println!(
            "Registro #{} gravado: {} em {} ({}, confiança {}).",
            o.id,
            km_text(o.km),
            format_datetime_pt(observed_at, tz),
            o.source.label_pt(),
            o.confidence().label_pt().to_lowercase()
        );
    }
    Ok(())
}

fn cmd_import(a: &Args) -> CmdResult {
    let mut db = open_db(a)?;
    let summary = match (a.inspection, a.obd.as_deref()) {
        (Some(inspection), None) => {
            let owner = db.inspection(inspection)?.vehicle_id;
            if chosen_vehicle(a, &db)?.is_some_and(|v| v != owner) {
                return Err(Failure::Other(format!(
                    "a inspeção nº {inspection} pertence ao veículo nº {owner}"
                )));
            }
            db.import_inspection_mileage(inspection)?
        }
        (None, Some(path)) => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| Failure::Other(format!("não foi possível ler {path}: {e}")))?;
            let read = parse_obd_mileage_json(&text)?;
            let vehicle = vehicle_id(a, &db)?;
            let summary = db.import_obd_mileage(vehicle, &read)?;
            if !a.json {
                for pid in &read.unsupported_pids {
                    println!("PID {pid:02X}: nenhum módulo informou suporte.");
                }
                for w in &read.warnings {
                    println!("Aviso da leitura: {}", single_line(w));
                }
            }
            summary
        }
        _ => {
            return Err(usage(
                "informe --inspection <n> ou --vehicle-id <n> (ou --plate) com --obd <arquivo>",
            ));
        }
    };
    print_import(&summary, a.json);
    Ok(())
}

fn cmd_report(a: &Args) -> CmdResult {
    let mut db = open_db(a)?;
    let id = vehicle_id(a, &db)?;
    let output = a
        .output
        .as_deref()
        .ok_or_else(|| usage("informe --output <arquivo.pdf>"))?;
    let analysis =
        db.analyze_mileage(id, a.tolerance_km.unwrap_or(DEFAULT_TOLERANCE_KM), now_ms())?;
    // The report cites a stored analysis, so it can be traced later.
    let analysis = db.save_mileage_analysis(&analysis)?;
    let history = db.mileage_history(id)?;
    write_mileage_report(&history, &analysis, &db.workshop()?, output)?;
    if a.json {
        println!(
            "{}",
            json!({ "analysis_id": analysis.id, "output": output })
        );
    } else {
        println!(
            "Análise nº {} gravada; relatório salvo em {output}.",
            analysis.id.unwrap_or_default()
        );
    }
    Ok(())
}

/// The exported file has no calibration files: they are in a folder.
const REMAP_FILES_NOTE: &str = "Atenção: os arquivos de calibração (remap) ficam na pasta de \
     arquivos e não entram no backup do banco. Copie essa pasta também.";

fn cmd_backup(a: &Args) -> CmdResult {
    match a.action.as_str() {
        "export" => {
            let output = a
                .output
                .as_deref()
                .ok_or_else(|| usage("informe --output"))?;
            let db = open_db(a)?;
            let now = now_ms();
            db.export_backup(output, now)?;
            let remap_files = db.backup_status(now)?.remap_files;
            if a.json {
                println!("{}", json!({"output": output, "remap_files": remap_files}));
            } else {
                println!("Backup gravado em {output}");
                if remap_files > 0 {
                    println!("{REMAP_FILES_NOTE}");
                }
            }
        }
        "import" => {
            let input = a.input.as_deref().ok_or_else(|| usage("informe --input"))?;
            if !a.yes {
                return Err(usage(
                    "a importação troca todos os dados do banco pelos do backup; confirme com --yes",
                ));
            }
            let mut db = open_db(a)?;
            let now = now_ms();
            let previous = format!("{}.antes-da-importacao-{now}.db", db_path(a)?);
            let done = db.import_backup(input, &previous, now)?;
            let remap_files = db.backup_status(now)?.remap_files;
            if a.json {
                println!(
                    "{}",
                    json!({
                        "input": input,
                        "source_schema_version": done.source_version,
                        "vehicles": done.vehicles,
                        "inspections": done.inspections,
                        "previous_data": previous,
                        "remap_files": remap_files,
                    })
                );
            } else {
                println!(
                    "Backup importado: {} veículo(s) e {} inspeção(ões).\n\
                     Os dados anteriores foram guardados em {previous}",
                    done.vehicles, done.inspections
                );
                if remap_files > 0 {
                    println!("{REMAP_FILES_NOTE}");
                }
            }
        }
        "status" => {
            let db = open_db(a)?;
            if let Some(days) = a.remind_days {
                db.set_backup_reminder_days(days)?;
            }
            let s = db.backup_status(now_ms())?;
            if a.json {
                println!(
                    "{}",
                    json!({
                        "last_backup_at": s.last_backup_at,
                        "reminder_days": s.reminder_days,
                        "due": s.due,
                        "remap_files": s.remap_files,
                    })
                );
                return Ok(());
            }
            let tz = db.workshop()?.utc_offset_minutes;
            println!(
                "Último backup: {}",
                s.last_backup_at
                    .map_or("nenhum".to_owned(), |at| format_datetime_pt(at, tz))
            );
            match s.reminder_days {
                0 => println!("Lembrete: desligado"),
                days => println!("Lembrete: a cada {days} dia(s)"),
            }
            if s.due {
                println!("Está na hora de fazer um novo backup.");
            }
        }
        "" => {
            return Err(usage(
                "informe backup export, backup import ou backup status",
            ));
        }
        other => return Err(usage(format!("comando desconhecido: backup {other}"))),
    }
    Ok(())
}

fn run(argv: &[String]) -> CmdResult {
    let a = parse_args(argv)?;
    match a.command.as_str() {
        "init" => cmd_init(&a),
        "vehicle" => cmd_vehicle(&a),
        "history" => cmd_history(&a),
        "analyze" => cmd_analyze(&a),
        "add" => cmd_add(&a),
        "import" => cmd_import(&a),
        "report" => cmd_report(&a),
        "backup" => cmd_backup(&a),
        "" => Err(usage("informe um comando")),
        other => Err(usage(format!("comando desconhecido: {other}"))),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if matches!(argv.as_slice(), [h] if h == "--help" || h == "-h") {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if matches!(argv.as_slice(), [v] if v == "--version" || v == "-V") {
        println!("mdn-scan-km {}", ext_data::version());
        return ExitCode::SUCCESS;
    }
    match run(&argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(msg)) => {
            eprintln!("Erro: {msg}\n\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Data(e)) => {
            eprintln!("Erro: {}", e.message_pt());
            ExitCode::FAILURE
        }
        Err(Failure::Other(msg)) => {
            eprintln!("Erro: {msg}");
            ExitCode::FAILURE
        }
    }
}
