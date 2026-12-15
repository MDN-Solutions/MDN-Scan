//! mdn-scan-remap: ECU calibration (remap) files: reading, comparison and
//! projects with an append-only history.
//!
//! Normally run through `mdn-scan remap <command>` (the C++ CLI forwards to
//! this program, installed next to it). It never talks to a vehicle or an
//! ECU: files read by another tool are imported, kept unchanged in two
//! read-only copies and compared. No network.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ext_data::remap::{
    CopyStatus, FileRole, FileStore, FirmwareDiff, FirmwareFormat, FirmwareImage, NewProjectFile,
    NewRemapProject, ProjectFile, RemapComparison, RemapProject, StoredFileCheck, compare,
    default_store_dir, hex, parse_firmware,
};
use ext_data::terminal::single_line;
use ext_data::{
    DataError, Database, crc32, format_datetime_pt, format_thousands, sha256_hex,
    write_remap_report,
};
// Everything printed goes through `ext_data::terminal` (text from files may
// carry terminal control sequences).
use ext_data::{safe_eprintln as eprintln, safe_println as println};
use serde_json::{Value, json};

const USAGE: &str = "\
Uso: mdn-scan remap <comando> [opções]

Arquivos de calibração de ECU (BIN, Intel HEX, S-record). Somente leitura e
análise: nada é gravado na ECU, os arquivos importados são guardados sem
alteração e o histórico dos projetos não é editado nem apagado.

Arquivos avulsos (não usam o banco):
  inspect  <arquivo>                   Formato, tamanho, hashes e faixas de memória
  diff     <ORI> <MOD>                 Compara dois arquivos (bytes por endereço)

Projetos (banco local + pasta de arquivos):
  init                                 Cria o banco e a pasta de arquivos, se faltarem
  new      --name <nome> [--vehicle-id <n> | --plate <placa> --vin <VIN>]
           [--vehicle <texto>] [--engine <texto>] [--ecu-manufacturer <texto>]
           [--ecu-model <texto>] [--ecu-hardware <nº>] [--ecu-software <nº>]
           [--responsible <nome>] [--notes <texto>]
                                       Cria um projeto (o veículo não precisa estar
                                       cadastrado)
  list                                 Lista os projetos
  import   --project <n> --role ori|mod --file <arquivo> [--label <texto>]
           [--responsible <nome>] [--notes <texto>]
                                       Adiciona um arquivo (um único ORI por projeto)
  compare  --project <n> --mod <nº do arquivo> [--responsible <nome>]
                                       Compara o MOD com o ORI e grava o resultado
  history  --project <n>               Projeto, arquivos, comparações e eventos
  note     --project <n> --text <texto> [--responsible <nome>]
                                       Acrescenta uma anotação ao histórico
  verify   [--project <n>]             Confere as duas cópias de cada arquivo
  report   --project <n> --output <arquivo.pdf>
                                       Gera o relatório PDF do projeto

Opções:
  --db <arquivo>          Banco de dados (ou variável MDN_SCAN_DB)
  --store <pasta>         Pasta dos arquivos (ou MDN_SCAN_STORE; padrão: pasta
                          <nome do banco>-arquivos-ecu ao lado do banco)
  --format bin|hex|srec   Formato do arquivo (padrão: detectado pelo conteúdo)
  --base <endereço>       Endereço inicial de arquivos BIN (ex.: 0x80000000)
  --json                  Saída em JSON
";

/// Regions printed by `diff` and `compare` (JSON has all stored ones).
const TEXT_REGIONS: usize = 20;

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

#[derive(Default)]
struct Args {
    command: String,
    positional: Vec<String>,
    db: Option<String>,
    store: Option<String>,
    format: Option<FirmwareFormat>,
    base: u32,
    project: Option<i64>,
    vehicle_id: Option<i64>,
    role: Option<FileRole>,
    file: Option<String>,
    modified: Option<i64>,
    output: Option<String>,
    name: Option<String>,
    plate: String,
    vin: Option<String>,
    vehicle: String,
    engine: String,
    ecu_manufacturer: String,
    ecu_model: String,
    ecu_hardware: String,
    ecu_software: String,
    responsible: String,
    label: String,
    notes: String,
    text: Option<String>,
    json: bool,
}

fn usage(text: impl Into<String>) -> Failure {
    Failure::Usage(text.into())
}

/// `0x1A2B`, `1A2Bh` or decimal.
fn parse_address(text: &str) -> Option<u32> {
    let t = text.trim();
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u32::from_str_radix(&h.replace('_', ""), 16).ok()
    } else if let Some(h) = t.strip_suffix('h').or_else(|| t.strip_suffix('H')) {
        u32::from_str_radix(h, 16).ok()
    } else {
        t.parse().ok()
    }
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
            match text.parse::<i64>() {
                Ok(n) if n > 0 => Ok(n),
                _ => Err(usage(format!("número inválido em {arg}: {text}"))),
            }
        };
        match arg.as_str() {
            "--json" => a.json = true,
            "--db" => a.db = Some(value()?),
            "--store" => a.store = Some(value()?),
            "--format" => {
                let text = value()?;
                a.format = Some(
                    FirmwareFormat::from_name(&text)
                        .ok_or_else(|| usage(format!("formato desconhecido: {text}")))?,
                );
            }
            "--base" => {
                let text = value()?;
                a.base = parse_address(&text)
                    .ok_or_else(|| usage(format!("endereço inválido: {text}")))?;
            }
            "--project" => a.project = Some(number(value()?)?),
            "--vehicle-id" => a.vehicle_id = Some(number(value()?)?),
            "--mod" => a.modified = Some(number(value()?)?),
            "--role" => {
                let text = value()?;
                a.role = Some(match text.to_ascii_lowercase().as_str() {
                    "ori" | "original" => FileRole::Original,
                    "mod" | "modified" | "modificado" => FileRole::Modified,
                    _ => return Err(usage(format!("papel inválido (use ori ou mod): {text}"))),
                });
            }
            "--file" => a.file = Some(value()?),
            "--output" => a.output = Some(value()?),
            "--name" => a.name = Some(value()?),
            "--plate" => a.plate = value()?,
            "--vin" => a.vin = Some(value()?),
            "--vehicle" => a.vehicle = value()?,
            "--engine" => a.engine = value()?,
            "--ecu-manufacturer" => a.ecu_manufacturer = value()?,
            "--ecu-model" => a.ecu_model = value()?,
            "--ecu-hardware" => a.ecu_hardware = value()?,
            "--ecu-software" => a.ecu_software = value()?,
            "--responsible" => a.responsible = value()?,
            "--label" => a.label = value()?,
            "--notes" => a.notes = value()?,
            "--text" => a.text = Some(value()?),
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(usage(format!("opção desconhecida: {other}")));
            }
            other if a.command.is_empty() => a.command = other.to_owned(),
            other => a.positional.push(other.to_owned()),
        }
    }
    let positional = match a.command.as_str() {
        "inspect" => 1,
        "diff" => 2,
        _ => 0,
    };
    if a.positional.len() > positional {
        return Err(usage(format!(
            "argumento inesperado: {}",
            a.positional.get(positional).map_or("", String::as_str)
        )));
    }
    Ok(a)
}

fn required<T: Clone>(value: Option<&T>, what: &str) -> Result<T, Failure> {
    value
        .cloned()
        .ok_or_else(|| usage(format!("informe {what}")))
}

// ------------------------------------------------------- database/store --

fn db_path(a: &Args) -> Result<String, Failure> {
    a.db.clone()
        .or_else(|| std::env::var("MDN_SCAN_DB").ok().filter(|p| !p.is_empty()))
        .ok_or_else(|| usage("informe o banco de dados com --db ou MDN_SCAN_DB"))
}

/// Opens an existing database: only `init` creates one, so a mistyped path
/// is an error instead of a new empty database.
fn open_db(a: &Args) -> Result<Database, Failure> {
    let path = db_path(a)?;
    if !Path::new(&path).exists() {
        return Err(Failure::Other(format!(
            "banco de dados não encontrado: {path}\nPara criar um banco novo, use: \
             mdn-scan remap init --db {path}"
        )));
    }
    Ok(Database::open(&path)?)
}

fn store_path(a: &Args) -> Result<PathBuf, Failure> {
    if let Some(store) = a.store.clone().or_else(|| {
        std::env::var("MDN_SCAN_STORE")
            .ok()
            .filter(|p| !p.is_empty())
    }) {
        return Ok(PathBuf::from(store));
    }
    Ok(default_store_dir(Path::new(&db_path(a)?)))
}

/// The store folder. Only `init` and `import` create it: for the commands
/// that read, a missing folder means a wrong path, and an empty new one
/// would make every file look lost.
fn open_store(a: &Args, create: bool) -> Result<FileStore, Failure> {
    let path = store_path(a)?;
    if !create && !path.is_dir() {
        return Err(Failure::Other(format!(
            "pasta de arquivos de calibração não encontrada: {}\nInforme a pasta com \
             --store ou MDN_SCAN_STORE.",
            path.display()
        )));
    }
    Ok(FileStore::open(path)?)
}

fn read_file(path: &str) -> Result<Vec<u8>, Failure> {
    let meta = std::fs::metadata(path)
        .map_err(|e| Failure::Other(format!("não foi possível ler {path}: {e}")))?;
    if !meta.is_file() {
        return Err(Failure::Other(format!("{path} não é um arquivo")));
    }
    if meta.len() > ext_data::remap::MAX_FILE_BYTES as u64 {
        return Err(DataError::InvalidFirmware(format!(
            "o arquivo tem {} bytes, acima do limite de {} bytes",
            meta.len(),
            ext_data::remap::MAX_FILE_BYTES
        ))
        .into());
    }
    std::fs::read(path).map_err(|e| Failure::Other(format!("não foi possível ler {path}: {e}")))
}

// ------------------------------------------------------------ helpers --

fn address(a: u32) -> String {
    format!("0x{a:08X}")
}

fn bytes(n: u64) -> String {
    if n == 1 {
        "1 byte".to_owned()
    } else {
        format!("{} bytes", format_thousands(n))
    }
}

fn when(db: &Database, t: i64) -> String {
    let tz = db.workshop().map_or(0, |w| w.utc_offset_minutes);
    format_datetime_pt(t, tz)
}

fn layout_json(layout: &[(u32, u64)]) -> Value {
    Value::Array(
        layout
            .iter()
            .map(|(start, len)| json!({ "start": start, "len": len }))
            .collect(),
    )
}

fn image_json(bytes_in: &[u8], image: &FirmwareImage) -> Value {
    json!({
        "format": image.format.as_str(),
        "size": bytes_in.len(),
        "data_bytes": image.data_len(),
        "sha256": sha256_hex(bytes_in),
        "crc32": format!("{:08X}", crc32(bytes_in)),
        "segments": layout_json(&image.layout()),
        "start_address": image.start_address,
        "header": image.header,
    })
}

fn project_json(p: &RemapProject) -> Value {
    let d = &p.data;
    json!({
        "id": p.id,
        "created_at": p.created_at,
        "name": d.name,
        "vehicle_id": d.vehicle_id,
        "plate": d.plate,
        "vin": d.vin,
        "vehicle": d.vehicle_description,
        "engine": d.engine,
        "ecu_manufacturer": d.ecu_manufacturer,
        "ecu_model": d.ecu_model,
        "ecu_hardware": d.ecu_hardware,
        "ecu_software": d.ecu_software,
        "responsible": d.responsible,
        "notes": d.notes,
    })
}

fn file_json(f: &ProjectFile) -> Value {
    json!({
        "id": f.id,
        "role": f.role.as_str(),
        "original_name": f.original_name,
        "label": f.label,
        "responsible": f.responsible,
        "notes": f.notes,
        "added_at": f.added_at,
        "format": f.file.format.as_str(),
        "size": f.file.size,
        "data_bytes": f.file.data_bytes,
        "base_address": f.file.base_address,
        "sha256": f.file.sha256,
        "crc32": format!("{:08X}", f.file.crc32),
        "segments": layout_json(&f.file.segments),
    })
}

fn comparison_json(c: &RemapComparison) -> Value {
    json!({
        "id": c.id,
        "project_id": c.project_id,
        "original_id": c.original_id,
        "modified_id": c.modified_id,
        "compared_at": c.compared_at,
        "identical": c.is_identical(),
        "changed_bytes": c.changed_bytes,
        "only_in_original_bytes": c.only_in_original_bytes,
        "only_in_modified_bytes": c.only_in_modified_bytes,
        "region_count": c.region_count,
        "regions": c.regions,
    })
}

fn check_json(c: &StoredFileCheck) -> Value {
    json!({
        "sha256": c.file.sha256,
        "primary": copy_name(c.check.primary),
        "backup": copy_name(c.check.backup),
        "intact": c.check.is_intact(),
    })
}

fn copy_name(s: CopyStatus) -> &'static str {
    match s {
        CopyStatus::Intact => "intact",
        CopyStatus::Missing => "missing",
        CopyStatus::Altered => "altered",
    }
}

fn print_layout(layout: &[(u32, u64)]) {
    for (start, len) in layout.iter().take(TEXT_REGIONS) {
        let end = u64::from(*start) + len - 1;
        println!("    {} – 0x{end:08X}  ({})", address(*start), bytes(*len));
    }
    if layout.len() > TEXT_REGIONS {
        println!("    … e mais {} faixa(s)", layout.len() - TEXT_REGIONS);
    }
}

fn print_diff_totals(changed: u64, ori_only: u64, mod_only: u64, regions: u64) {
    if changed == 0 && ori_only == 0 && mod_only == 0 {
        println!("Arquivos idênticos: mesmos bytes nos mesmos endereços.");
        return;
    }
    println!(
        "Bytes alterados: {} · só no ORI: {} · só no MOD: {} · regiões: {}",
        bytes(changed),
        bytes(ori_only),
        bytes(mod_only),
        format_thousands(regions)
    );
}

fn print_regions<'r>(
    regions: impl Iterator<Item = (u32, u64, &'r str, String, String)>,
    total: u64,
) {
    let mut shown = 0u64;
    for (start, len, kind, ori, modified) in regions.take(TEXT_REGIONS) {
        println!("  {}  {:>14}  {kind}", address(start), bytes(len));
        if !ori.is_empty() {
            println!("      ORI {ori}");
        }
        if !modified.is_empty() {
            println!("      MOD {modified}");
        }
        shown += 1;
    }
    if total > shown {
        println!(
            "  … e mais {} região(ões) (use --json para a lista completa)",
            format_thousands(total - shown)
        );
    }
}

// ------------------------------------------------------------ commands --

fn cmd_inspect(a: &Args) -> CmdResult {
    let path = required(a.positional.first(), "o arquivo")?;
    let data = read_file(&path)?;
    let image = parse_firmware(&data, a.format, a.base)?;
    if a.json {
        println!("{}", image_json(&data, &image));
        return Ok(());
    }
    println!("Arquivo: {path}");
    println!("Formato: {}", image.format.label_pt());
    println!("Tamanho: {}", bytes(data.len() as u64));
    println!("Bytes de dados: {}", bytes(image.data_len()));
    println!("SHA-256: {}", sha256_hex(&data));
    println!("CRC-32: {:08X}", crc32(&data));
    if let Some(header) = &image.header {
        println!("Cabeçalho: {}", single_line(header));
    }
    if let Some(start) = image.start_address {
        println!("Endereço de execução: {}", address(start));
    }
    println!("Faixas de memória:");
    print_layout(&image.layout());
    Ok(())
}

fn diff_json(d: &FirmwareDiff) -> Value {
    json!({
        "identical": d.is_identical(),
        "truncated": d.is_truncated(),
        "changed_bytes": d.changed_bytes,
        "only_in_original_bytes": d.only_in_original_bytes,
        "only_in_modified_bytes": d.only_in_modified_bytes,
        "region_count": d.region_count,
        "regions": d.regions.iter().map(|r| json!({
            "start": r.start,
            "len": r.len,
            "kind": r.kind.as_str(),
            "original": hex(&r.original),
            "modified": hex(&r.modified),
        })).collect::<Vec<_>>(),
    })
}

fn cmd_diff(a: &Args) -> CmdResult {
    let ori_path = required(a.positional.first(), "o arquivo ORI e o MOD")?;
    let mod_path = required(a.positional.get(1), "o arquivo MOD")?;
    let ori_data = read_file(&ori_path)?;
    let mod_data = read_file(&mod_path)?;
    let ori = parse_firmware(&ori_data, a.format, a.base)?;
    let modified = parse_firmware(&mod_data, a.format, a.base)?;
    let d = compare(&ori, &modified);
    if a.json {
        println!(
            "{}",
            json!({
                "original": image_json(&ori_data, &ori),
                "modified": image_json(&mod_data, &modified),
                "diff": diff_json(&d),
            })
        );
        return Ok(());
    }
    println!(
        "ORI: {ori_path} ({}, SHA-256 {})",
        ori.format.label_pt(),
        sha256_hex(&ori_data)
    );
    println!(
        "MOD: {mod_path} ({}, SHA-256 {})",
        modified.format.label_pt(),
        sha256_hex(&mod_data)
    );
    print_diff_totals(
        d.changed_bytes,
        d.only_in_original_bytes,
        d.only_in_modified_bytes,
        d.region_count,
    );
    print_regions(
        d.regions.iter().map(|r| {
            (
                r.start,
                r.len,
                r.kind.label_pt(),
                hex(&r.original),
                hex(&r.modified),
            )
        }),
        d.region_count,
    );
    Ok(())
}

fn cmd_init(a: &Args) -> CmdResult {
    let path = db_path(a)?;
    let (_db, init) = Database::initialize(&path)?;
    let store = open_store(a, true)?;
    if a.json {
        println!(
            "{}",
            json!({
                "db": path,
                "created": init.created,
                "schema_version": init.version,
                "store": store.root(),
            })
        );
        return Ok(());
    }
    println!(
        "{}.\nArquivo: {path}\nVersão do esquema: {}\nPasta de arquivos: {}",
        if init.created {
            "Banco de dados criado"
        } else {
            "Banco de dados existente mantido; nenhum registro foi alterado"
        },
        init.version,
        store.root().display()
    );
    Ok(())
}

fn cmd_new(a: &Args) -> CmdResult {
    let name = required(a.name.as_ref(), "o nome do projeto com --name")?;
    let mut db = open_db(a)?;
    let project = db.create_remap_project(&NewRemapProject {
        name,
        vehicle_id: a.vehicle_id,
        plate: a.plate.clone(),
        vin: a.vin.clone(),
        vehicle_description: a.vehicle.clone(),
        engine: a.engine.clone(),
        ecu_manufacturer: a.ecu_manufacturer.clone(),
        ecu_model: a.ecu_model.clone(),
        ecu_hardware: a.ecu_hardware.clone(),
        ecu_software: a.ecu_software.clone(),
        responsible: a.responsible.clone(),
        notes: a.notes.clone(),
    })?;
    if a.json {
        println!("{}", project_json(&project));
    } else {
        println!("Projeto nº {} criado: {}", project.id, project.data.name);
    }
    Ok(())
}

fn cmd_list(a: &Args) -> CmdResult {
    let db = open_db(a)?;
    let projects = db.remap_projects()?;
    if a.json {
        let list: Vec<Value> = projects
            .iter()
            .map(|s| {
                let mut v = project_json(&s.project);
                if let Some(o) = v.as_object_mut() {
                    o.insert("plate".into(), json!(s.plate));
                    o.insert("files".into(), json!(s.files));
                    o.insert("comparisons".into(), json!(s.comparisons));
                    o.insert("last_event_at".into(), json!(s.last_event_at));
                }
                v
            })
            .collect();
        println!("{}", Value::Array(list));
        return Ok(());
    }
    if projects.is_empty() {
        println!("Nenhum projeto de calibração.");
    }
    for s in &projects {
        println!(
            "nº {:<4} {:<10} {}  ({} arquivo(s), {} comparação(ões); último evento {})",
            s.project.id,
            if s.plate.is_empty() { "—" } else { &s.plate },
            s.project.data.name,
            s.files,
            s.comparisons,
            when(&db, s.last_event_at)
        );
    }
    Ok(())
}

fn cmd_import(a: &Args) -> CmdResult {
    let project = required(a.project.as_ref(), "o projeto com --project")?;
    let role = required(a.role.as_ref(), "o papel do arquivo com --role ori|mod")?;
    let path = required(a.file.as_ref(), "o arquivo com --file")?;
    let mut db = open_db(a)?;
    // Before reading the file: a missing project is the likelier mistake.
    db.remap_project(project)?;
    let data = read_file(&path)?;
    let store = open_store(a, true)?;
    let file = db.add_remap_file(
        project,
        &store,
        &data,
        &NewProjectFile {
            role,
            original_name: path.clone(),
            format: a.format,
            base_address: a.base,
            label: a.label.clone(),
            responsible: a.responsible.clone(),
            notes: a.notes.clone(),
        },
    )?;
    if a.json {
        println!("{}", file_json(&file));
        return Ok(());
    }
    println!(
        "Arquivo nº {} adicionado ao projeto nº {project} como {}.",
        file.id,
        file.role.label_pt()
    );
    println!(
        "Formato: {} · {} · SHA-256 {}",
        file.file.format.label_pt(),
        bytes(file.file.size),
        file.file.sha256
    );
    println!(
        "Guardado sem alteração em duas cópias somente leitura em {}",
        store.root().display()
    );
    Ok(())
}

fn print_comparison(c: &RemapComparison) {
    print_diff_totals(
        c.changed_bytes,
        c.only_in_original_bytes,
        c.only_in_modified_bytes,
        c.region_count,
    );
    print_regions(
        c.regions.iter().map(|r| {
            let kind = r.kind().map_or("?", |k| k.label_pt());
            (r.start, r.len, kind, r.original.clone(), r.modified.clone())
        }),
        c.region_count,
    );
}

fn cmd_compare(a: &Args) -> CmdResult {
    let project = required(a.project.as_ref(), "o projeto com --project")?;
    let modified = required(a.modified.as_ref(), "o arquivo MOD com --mod")?;
    let mut db = open_db(a)?;
    let store = open_store(a, false)?;
    let c = db.compare_remap_files(project, modified, &store, &a.responsible)?;
    if a.json {
        println!("{}", comparison_json(&c));
        return Ok(());
    }
    println!(
        "Comparação nº {} gravada: arquivo nº {} (ORI) × nº {} (MOD).",
        c.id, c.original_id, c.modified_id
    );
    print_comparison(&c);
    Ok(())
}

fn cmd_history(a: &Args) -> CmdResult {
    let project = required(a.project.as_ref(), "o projeto com --project")?;
    let db = open_db(a)?;
    let p = db.remap_project(project)?;
    let files = db.project_files(project)?;
    let comparisons = db.remap_comparisons(project)?;
    let events = db.remap_events(project)?;
    if a.json {
        println!(
            "{}",
            json!({
                "project": project_json(&p),
                "files": files.iter().map(file_json).collect::<Vec<_>>(),
                "comparisons": comparisons.iter().map(comparison_json).collect::<Vec<_>>(),
                "events": events.iter().map(|e| json!({
                    "id": e.id,
                    "at": e.at,
                    "kind": e.kind.as_str(),
                    "responsible": e.responsible,
                    "detail": e.detail,
                })).collect::<Vec<_>>(),
            })
        );
        return Ok(());
    }
    let d = &p.data;
    println!("Projeto nº {} — {}", p.id, d.name);
    println!("Criado em {}", when(&db, p.created_at));
    for (label, value) in [
        ("Placa", d.plate.as_str()),
        ("VIN", d.vin.as_deref().unwrap_or("")),
        ("Veículo", &d.vehicle_description),
        ("Motor", &d.engine),
        ("ECU", &format!("{} {}", d.ecu_manufacturer, d.ecu_model)),
        ("Hardware", &d.ecu_hardware),
        ("Software", &d.ecu_software),
        ("Responsável", &d.responsible),
        ("Observações", &d.notes),
    ] {
        if !value.trim().is_empty() {
            println!("{label}: {}", value.trim());
        }
    }
    println!("\nArquivos:");
    if files.is_empty() {
        println!("  nenhum");
    }
    for f in &files {
        println!(
            "  nº {:<4} {:<15} {}  ({}, {}, SHA-256 {})",
            f.id,
            f.role.label_pt(),
            f.original_name,
            f.file.format.label_pt(),
            bytes(f.file.size),
            f.file.sha256
        );
    }
    println!("\nComparações:");
    if comparisons.is_empty() {
        println!("  nenhuma");
    }
    for c in &comparisons {
        println!(
            "  nº {} em {}: ORI nº {} × MOD nº {}",
            c.id,
            when(&db, c.compared_at),
            c.original_id,
            c.modified_id
        );
        print_comparison(c);
    }
    println!("\nHistórico:");
    for e in &events {
        println!(
            "  {}  {:<22} {}{}",
            when(&db, e.at),
            e.kind.label_pt(),
            e.detail,
            if e.responsible.is_empty() {
                String::new()
            } else {
                format!(" (por {})", e.responsible)
            }
        );
    }
    Ok(())
}

fn cmd_note(a: &Args) -> CmdResult {
    let project = required(a.project.as_ref(), "o projeto com --project")?;
    let text = required(a.text.as_ref(), "a anotação com --text")?;
    let mut db = open_db(a)?;
    db.add_remap_note(project, &a.responsible, &text)?;
    if a.json {
        println!("{}", json!({ "project": project, "note": text }));
    } else {
        println!("Anotação acrescentada ao projeto nº {project}.");
    }
    Ok(())
}

fn cmd_verify(a: &Args) -> CmdResult {
    let db = open_db(a)?;
    let store = open_store(a, false)?;
    let checks = db.verify_remap_files(&store, a.project)?;
    let damaged = checks.iter().filter(|c| !c.check.is_intact()).count();
    if a.json {
        println!(
            "{}",
            json!({
                "store": store.root(),
                "files": checks.len(),
                "damaged": damaged,
                "checks": checks.iter().map(check_json).collect::<Vec<_>>(),
            })
        );
    } else {
        println!("Pasta: {}", store.root().display());
        for c in &checks {
            println!(
                "  {}  principal: {:<8}  reserva: {}",
                c.file.sha256,
                c.check.primary.label_pt(),
                c.check.backup.label_pt()
            );
        }
        if damaged == 0 {
            println!(
                "{} arquivo(s) conferido(s): todas as cópias íntegras.",
                checks.len()
            );
        }
    }
    if damaged > 0 {
        return Err(Failure::Data(DataError::Integrity(format!(
            "{damaged} arquivo(s) com cópia ausente ou alterada; nada foi corrigido \
             automaticamente"
        ))));
    }
    Ok(())
}

fn cmd_report(a: &Args) -> CmdResult {
    let project = required(a.project.as_ref(), "o projeto com --project")?;
    let output = required(a.output.as_ref(), "o arquivo PDF com --output")?;
    let db = open_db(a)?;
    let store = open_store(a, false)?;
    let detail = db.remap_project_detail(project, &store)?;
    write_remap_report(&detail, &db.workshop()?, &output)?;
    let damaged = detail
        .integrity
        .iter()
        .filter(|c| !c.check.is_intact())
        .count();
    if a.json {
        println!(
            "{}",
            json!({ "project": project, "output": output, "damaged_files": damaged })
        );
    } else {
        println!("Relatório do projeto nº {project} gravado em {output}");
        if damaged > 0 {
            println!(
                "Atenção: {damaged} arquivo(s) com cópia ausente ou alterada (ver relatório)."
            );
        }
    }
    Ok(())
}

fn run(argv: &[String]) -> CmdResult {
    let a = parse_args(argv)?;
    match a.command.as_str() {
        "inspect" => cmd_inspect(&a),
        "diff" => cmd_diff(&a),
        "init" => cmd_init(&a),
        "new" => cmd_new(&a),
        "list" => cmd_list(&a),
        "import" => cmd_import(&a),
        "compare" => cmd_compare(&a),
        "history" => cmd_history(&a),
        "note" => cmd_note(&a),
        "verify" => cmd_verify(&a),
        "report" => cmd_report(&a),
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
        println!("mdn-scan-remap {}", ext_data::version());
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
