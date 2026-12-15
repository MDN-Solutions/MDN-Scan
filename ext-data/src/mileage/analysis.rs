//! Deterministic rules of the mileage analysis (rules version 1).
//!
//! The function is pure: the same observations, vehicle, tolerance and "now"
//! always give the same result. It reports patterns found in the stored data
//! and the legitimate explanations those patterns do not rule out; it never
//! states that a vehicle was tampered with.
//!
//! # Rules
//!
//! Only odometer values ([`MileageQuantity::Odometer`]) are compared with each
//! other; the partial counters of PIDs 0x21/0x31 are only checked against the
//! odometer of the same session (R7).
//!
//! * **R1 — evidence intact:** a row whose fields no longer match its SHA-256
//!   is left out ([`InconsistencyKind::EvidenceAltered`]).
//! * **R2 — dated:** undated values are kept and listed but left out of the
//!   chronology; dates more than one day in the future are left out
//!   ([`InconsistencyKind::FutureDate`]).
//! * **R3 — VIN:** a value read or declared with a VIN different from the
//!   vehicle's is left out of the comparisons ([`InconsistencyKind::VinMismatch`]).
//! * **R4 — duplicates:** the same km of the same channel on the same UTC day
//!   is one value; the others are left out ([`InconsistencyKind::Duplicate`]).
//! * **R5 — sessions:** values of different channels taken in the same
//!   inspection, or within one hour, must agree within the tolerance
//!   ([`InconsistencyKind::ModuleDivergence`]).
//! * **R6 — chronology:** a value lower (beyond the tolerance) than the highest
//!   earlier value of the same channel is a [`InconsistencyKind::Rollback`];
//!   lower than an earlier value of another channel, an
//!   [`InconsistencyKind::IncompatibleWithHistory`].
//! * **R7 — partial counters:** distance since codes cleared or with the MIL
//!   on cannot exceed the odometer of the same ECU and session
//!   ([`InconsistencyKind::CounterAboveOdometer`]); 65535 km is the counter's
//!   ceiling and is not compared.
//!
//! # Classification
//!
//! In order: a rollback between two values of confidence Medium or High is
//! `POSSIBLE_ROLLBACK` (never downgraded: a dashboard that went back while the
//! engine ECU kept its value is the classic tampering pattern, so a module
//! replacement is listed as an explanation, not assumed); an electronic
//! reading carrying the VIN of another vehicle is
//! `MODULE_REPLACEMENT_SUSPECTED`; any other finding except duplicates is
//! `INCONSISTENT`; fewer than two dated odometer values compared is
//! `INSUFFICIENT_DATA`; otherwise `CONSISTENT`.

use std::collections::{BTreeMap, BTreeSet};

use crate::format::format_thousands;
use crate::model::{TimestampMs, Vehicle};

use super::model::{
    ExcludedObservation, InconsistencyKind, MileageAnalysis, MileageClassification,
    MileageConfidence, MileageInconsistency, MileageObservation, MileageQuantity, MileageSource,
};

/// Version of the rules; stored with every analysis.
pub const RULES_VERSION: u32 = 1;

/// Default tolerance of every comparison, in km: the dashboard shows whole
/// kilometres (truncation of up to 1 km), PID 0xA6 has 0.1 km resolution and
/// stored values are rounded to whole km. Two readings of an unchanged
/// odometer can therefore differ by up to 2 km.
pub const DEFAULT_TOLERANCE_KM: u32 = 2;

/// Saturation value of the 16-bit partial counters (PIDs 0x21 and 0x31).
const COUNTER_CEILING_KM: u32 = 65_535;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// Runs the rules on every observation of a vehicle.
#[must_use]
pub fn analyze(
    vehicle: &Vehicle,
    observations: &[MileageObservation],
    tolerance_km: u32,
    now: TimestampMs,
) -> MileageAnalysis {
    let mut run = Run {
        vehicle,
        tolerance: tolerance_km,
        excluded: Vec::new(),
        findings: Vec::new(),
        foreign_modules: BTreeSet::new(),
    };

    // R1, R2, R3.
    let mut candidates: Vec<&MileageObservation> = Vec::new();
    for o in observations {
        if !o.evidence_intact() {
            run.exclude(
                o.id,
                "os dados do registro não conferem com a evidência gravada",
            );
            run.finding(
                InconsistencyKind::EvidenceAltered,
                &[o],
                format!(
                    "Os campos do registro nº {} não correspondem à evidência gravada \
                     quando ele foi criado (SHA-256 e valor convertido em km).",
                    o.id
                ),
                &[
                    "edição do arquivo do banco de dados por outro programa",
                    "corrupção do arquivo",
                ],
            );
            continue;
        }
        let Some(at) = o.observed_at else {
            run.exclude(o.id, "registro sem data: não entra na cronologia");
            continue;
        };
        if at > now.saturating_add(DAY_MS) {
            run.exclude(o.id, "data no futuro");
            run.finding(
                InconsistencyKind::FutureDate,
                &[o],
                format!(
                    "O registro nº {} tem data posterior à data da análise.",
                    o.id
                ),
                &[
                    "data digitada errada",
                    "relógio do computador ou do adaptador ajustado errado",
                ],
            );
            continue;
        }
        if run.vin_differs(o) {
            run.exclude(o.id, "VIN diferente do cadastrado no veículo");
            let read = o.source == MileageSource::Electronic;
            if read {
                run.foreign_modules.insert(o.id);
            }
            run.finding(
                InconsistencyKind::VinMismatch,
                &[o],
                format!(
                    "O registro nº {} foi obtido com o VIN {}, diferente do VIN cadastrado {}.",
                    o.id,
                    o.vin.as_deref().unwrap_or(""),
                    vehicle.vin.as_deref().unwrap_or("")
                ),
                if read {
                    &[
                        "módulo substituído por outro vindo de outro veículo",
                        "VIN cadastrado incorretamente",
                    ]
                } else {
                    &[
                        "VIN digitado incorretamente",
                        "VIN cadastrado incorretamente",
                    ]
                },
            );
            continue;
        }
        candidates.push(o);
    }
    candidates.sort_by_key(|o| (o.observed_at, o.id));

    let (odometer, counters): (Vec<&MileageObservation>, Vec<&MileageObservation>) = candidates
        .into_iter()
        .partition(|o| o.quantity == MileageQuantity::Odometer);

    let used = run.remove_duplicates(odometer);
    run.check_sessions(&used);
    let rollbacks = run.check_chronology(&used);
    run.check_counters(&used, &counters);

    let latest = used
        .iter()
        .max_by_key(|o| (o.observed_at, o.confidence(), o.id))
        .copied();
    let classification = run.classify(&rollbacks, used.len());
    let justification = run.justify(classification, used.len());
    let limitations = limitations(observations, &used, tolerance_km);

    MileageAnalysis {
        id: None,
        vehicle_id: vehicle.id,
        analyzed_at: now,
        rules_version: RULES_VERSION,
        tolerance_km,
        classification,
        justification,
        latest_km: latest.map(|o| o.km),
        latest_observation_id: latest.map(|o| o.id),
        observations_used: used.iter().map(|o| o.id).collect(),
        observations_excluded: run.excluded,
        inconsistencies: run.findings,
        limitations,
    }
}

struct Run<'v> {
    vehicle: &'v Vehicle,
    tolerance: u32,
    excluded: Vec<ExcludedObservation>,
    findings: Vec<MileageInconsistency>,
    /// Electronic readings that carried the VIN of another vehicle.
    foreign_modules: BTreeSet<i64>,
}

/// A rollback found by R6, with the confidence of the weaker of its two values.
struct Rollback {
    confidence: MileageConfidence,
}

fn km(value: u32) -> String {
    format!("{} km", format_thousands(u64::from(value)))
}

fn date_of(o: &MileageObservation) -> Option<i64> {
    o.observed_at.map(|t| t.div_euclid(DAY_MS))
}

fn same_session(a: &MileageObservation, b: &MileageObservation) -> bool {
    if let (Some(x), Some(y)) = (a.inspection_id, b.inspection_id) {
        return x == y;
    }
    match (a.observed_at, b.observed_at) {
        (Some(x), Some(y)) => x.abs_diff(y) <= HOUR_MS.unsigned_abs(),
        _ => false,
    }
}

/// Whether `low` and `high` look like the same distance given once in miles
/// and once in km (ratio 1.609344 within 1%).
fn unit_mix_up(low: u32, high: u32) -> bool {
    if low == 0 {
        return false;
    }
    let ratio = f64::from(high) / f64::from(low);
    (ratio / super::model::KM_PER_MILE - 1.0).abs() < 0.01
}

impl Run<'_> {
    fn exclude(&mut self, id: i64, reason: &str) {
        self.excluded.push(ExcludedObservation {
            observation_id: id,
            reason: reason.to_owned(),
        });
    }

    fn finding(
        &mut self,
        kind: InconsistencyKind,
        involved: &[&MileageObservation],
        justification: String,
        explanations: &[&str],
    ) {
        self.findings.push(MileageInconsistency {
            kind,
            observation_ids: involved.iter().map(|o| o.id).collect(),
            confidence: involved
                .iter()
                .map(|o| o.confidence())
                .min()
                .unwrap_or(MileageConfidence::Low),
            justification,
            possible_explanations: explanations.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    fn vin_differs(&self, o: &MileageObservation) -> bool {
        match (o.vin.as_deref(), self.vehicle.vin.as_deref()) {
            (Some(seen), Some(registered)) => {
                let seen = seen.trim();
                !seen.is_empty() && !seen.eq_ignore_ascii_case(registered.trim())
            }
            _ => false,
        }
    }

    // R4.
    fn remove_duplicates<'o>(
        &mut self,
        odometer: Vec<&'o MileageObservation>,
    ) -> Vec<&'o MileageObservation> {
        let mut groups: BTreeMap<(String, u32, Option<i64>), Vec<&MileageObservation>> =
            BTreeMap::new();
        for o in &odometer {
            groups
                .entry((o.channel(), o.km, date_of(o)))
                .or_default()
                .push(o);
        }
        let mut dropped = BTreeSet::new();
        for group in groups.values() {
            let Some((keep, rest)) = group.split_first() else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            for o in rest {
                dropped.insert(o.id);
                self.exclude(o.id, &format!("duplicata do registro nº {}", keep.id));
            }
            self.finding(
                InconsistencyKind::Duplicate,
                group,
                format!(
                    "{} registros com {} no mesmo dia e no mesmo módulo ({}); \
                     apenas o nº {} foi comparado.",
                    group.len(),
                    km(keep.km),
                    keep.module_label(),
                    keep.id
                ),
                &[
                    "o mesmo dado importado de fontes diferentes",
                    "veículo sem rodar entre as leituras",
                ],
            );
        }
        odometer
            .into_iter()
            .filter(|o| !dropped.contains(&o.id))
            .collect()
    }

    // R5.
    fn check_sessions(&mut self, used: &[&MileageObservation]) {
        let mut reported = BTreeSet::new();
        for (i, a) in used.iter().enumerate() {
            for b in used.iter().skip(i + 1) {
                if a.channel() == b.channel() || !same_session(a, b) {
                    continue;
                }
                let (low, high) = if a.km <= b.km { (a, b) } else { (b, a) };
                if high.km - low.km <= self.tolerance || !reported.insert((low.id, high.id)) {
                    continue;
                }
                let mut why = vec![
                    "módulo (painel, ECU, ABS, BCM) substituído e não reprogramado com a \
                     quilometragem do veículo",
                    "erro de digitação no valor informado",
                    "erro de leitura ou resposta de outro módulo",
                ];
                if unit_mix_up(low.km, high.km) {
                    why.insert(0, "um valor em milhas e o outro em quilômetros");
                }
                self.finding(
                    InconsistencyKind::ModuleDivergence,
                    &[low, high],
                    format!(
                        "Na mesma sessão, {} informa {} e {} informa {} \
                         (diferença de {}, tolerância de {}).",
                        low.module_label(),
                        km(low.km),
                        high.module_label(),
                        km(high.km),
                        km(high.km - low.km),
                        km(self.tolerance)
                    ),
                    &why,
                );
            }
        }
    }

    // R6.
    fn check_chronology(&mut self, used: &[&MileageObservation]) -> Vec<Rollback> {
        let mut rollbacks = Vec::new();
        for (i, b) in used.iter().enumerate() {
            let earlier = used
                .iter()
                .take(i)
                .filter(|a| a.observed_at < b.observed_at && !same_session(a, b));
            let floor = b.km.saturating_add(self.tolerance);
            // Among the earlier values above this one, the most reliable (then
            // the highest) is the reference.
            let same = earlier
                .clone()
                .filter(|a| a.channel() == b.channel() && a.km > floor)
                .max_by_key(|a| (a.confidence(), a.km));
            let other = earlier
                .filter(|a| a.channel() != b.channel() && a.km > floor)
                .max_by_key(|a| (a.confidence(), a.km));

            if let Some(a) = same {
                let mut why = vec![
                    "módulo substituído (o valor recomeça da quilometragem do módulo novo)",
                    "erro de digitação em um dos registros",
                    "registro anterior atribuído ao veículo errado",
                ];
                if unit_mix_up(b.km, a.km) {
                    why.insert(0, "um valor em milhas e o outro em quilômetros");
                }
                self.finding(
                    InconsistencyKind::Rollback,
                    &[a, b],
                    format!(
                        "{} ({}) registrou {} em uma data posterior ao registro nº {}, \
                         que tinha {} (redução de {}).",
                        b.module_label(),
                        b.source.label_pt(),
                        km(b.km),
                        a.id,
                        km(a.km),
                        km(a.km - b.km)
                    ),
                    &why,
                );
                rollbacks.push(Rollback {
                    confidence: a.confidence().min(b.confidence()),
                });
            } else if let Some(a) = other {
                self.finding(
                    InconsistencyKind::IncompatibleWithHistory,
                    &[a, b],
                    format!(
                        "{} registrou {}, abaixo dos {} registrados antes por {} \
                         (registro nº {}).",
                        b.module_label(),
                        km(b.km),
                        km(a.km),
                        a.module_label(),
                        a.id
                    ),
                    &[
                        "os módulos guardam quilometragens próprias (por exemplo, um \
                         deles foi substituído)",
                        "erro de digitação em um dos registros",
                    ],
                );
            }
        }
        rollbacks
    }

    // R7.
    fn check_counters(&mut self, used: &[&MileageObservation], counters: &[&MileageObservation]) {
        for c in counters {
            if c.km >= COUNTER_CEILING_KM {
                continue;
            }
            let odometer = used
                .iter()
                .filter(|o| {
                    o.source == MileageSource::Electronic
                        && o.ecu_address == c.ecu_address
                        && same_session(o, c)
                })
                .min_by_key(|o| o.km);
            if let Some(o) = odometer.filter(|o| c.km > o.km.saturating_add(self.tolerance)) {
                self.finding(
                    InconsistencyKind::CounterAboveOdometer,
                    &[o, c],
                    format!(
                        "{} informou {} de \"{}\", acima do odômetro de {} informado pelo \
                         mesmo módulo na mesma sessão.",
                        c.module_label(),
                        km(c.km),
                        c.quantity.label_pt(),
                        km(o.km)
                    ),
                    &[
                        "módulo vindo de outro veículo",
                        "contador mantido pelo módulo de forma diferente da especificada",
                    ],
                );
            }
        }
    }

    fn classify(&self, rollbacks: &[Rollback], used: usize) -> MileageClassification {
        let reliable_rollback = rollbacks
            .iter()
            .any(|r| r.confidence >= MileageConfidence::Medium);
        let other_findings = self
            .findings
            .iter()
            .any(|f| f.kind != InconsistencyKind::Duplicate);
        if reliable_rollback {
            MileageClassification::PossibleRollback
        } else if !self.foreign_modules.is_empty() {
            MileageClassification::ModuleReplacementSuspected
        } else if other_findings {
            MileageClassification::Inconsistent
        } else if used < 2 {
            MileageClassification::InsufficientData
        } else {
            MileageClassification::Consistent
        }
    }

    fn justify(&self, classification: MileageClassification, used: usize) -> String {
        let count =
            |kind: InconsistencyKind| self.findings.iter().filter(|f| f.kind == kind).count();
        let mut text = match classification {
            MileageClassification::Consistent => format!(
                "Os {used} registros de odômetro comparados aumentam ao longo do tempo e os \
                 módulos lidos na mesma sessão concordam dentro da tolerância de {}.",
                km(self.tolerance)
            ),
            MileageClassification::InsufficientData => format!(
                "Há {used} registro(s) de odômetro com data que pode(m) ser comparado(s); são \
                 necessários pelo menos dois para avaliar a evolução da quilometragem."
            ),
            MileageClassification::PossibleRollback => format!(
                "{} registro(s) abaixo de leitura anterior do mesmo módulo, ambos com \
                 confiança média ou alta. É um padrão nos dados registrados compatível com \
                 redução do odômetro, mas também com as explicações listadas em cada \
                 inconsistência; não é prova de adulteração e exige verificação física e \
                 documental.",
                count(InconsistencyKind::Rollback)
            ),
            MileageClassification::ModuleReplacementSuspected => format!(
                "{} leitura(s) eletrônica(s) com o VIN de outro veículo: o padrão é compatível \
                 com módulo vindo de outro veículo. A quilometragem desse módulo não representa \
                 a do veículo cadastrado.",
                self.foreign_modules.len()
            ),
            MileageClassification::Inconsistent => format!(
                "{} inconsistência(s) sem redução entre leituras de confiança média ou alta do \
                 mesmo módulo (veja cada uma com suas possíveis explicações).",
                self.findings
                    .iter()
                    .filter(|f| f.kind != InconsistencyKind::Duplicate)
                    .count()
            ),
        };
        if classification == MileageClassification::PossibleRollback
            && !self.foreign_modules.is_empty()
        {
            text.push_str(
                " Há também leitura(s) com VIN de outro veículo, o que indica substituição de \
                 módulo; as duas situações podem coexistir.",
            );
        }
        text
    }
}

fn limitations(
    all: &[MileageObservation],
    used: &[&MileageObservation],
    tolerance_km: u32,
) -> Vec<String> {
    let mut out = vec![
        "A análise usa apenas os registros armazenados para este veículo. A ausência de \
         inconsistências não garante que a quilometragem esteja correta."
            .to_owned(),
        "A classificação descreve um padrão nos dados; não constitui prova de adulteração \
         nem laudo pericial."
            .to_owned(),
        format!(
            "Comparações feitas com tolerância de {} (arredondamentos do painel, da \
             resolução de 0,1 km do PID 0xA6 e dos valores gravados).",
            km(tolerance_km)
        ),
        "A confiança de cada registro é uma categoria com critérios fixos (Alta: leitura \
         eletrônica com data e resposta bruta que confere; Média: valor com data informado \
         em inspeção ou com documento de referência; Baixa: demais casos), não uma \
         probabilidade."
            .to_owned(),
    ];
    if !all.iter().any(|o| o.source == MileageSource::Electronic) {
        out.push(
            "Nenhuma leitura eletrônica registrada: todos os valores foram declarados por \
             pessoas ou documentos."
                .to_owned(),
        );
    }
    if all.iter().any(|o| o.quantity != MileageQuantity::Odometer) {
        out.push(
            "Os PIDs 0x21 e 0x31 medem distâncias parciais (com a luz de injeção acesa e \
             desde o apagamento dos códigos), não a quilometragem total; são usados apenas \
             para conferir o odômetro da mesma sessão."
                .to_owned(),
        );
    }
    out.push(
        "O PID 0xA6 (odômetro) é opcional na norma SAE J1979 e muitos veículos não o \
         informam; leituras específicas de fabricante (painel, ABS, BCM) não estão \
         implementadas nesta versão."
            .to_owned(),
    );
    let undated = all.iter().filter(|o| o.observed_at.is_none()).count();
    if undated > 0 {
        out.push(format!(
            "{undated} registro(s) sem data ficaram fora da cronologia."
        ));
    }
    if used.len() < 2 {
        out.push("Menos de dois registros de odômetro comparáveis.".to_owned());
    }
    out
}
