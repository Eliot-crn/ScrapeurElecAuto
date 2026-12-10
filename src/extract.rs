//! Extraction d'informations importantes : véhicule (marque, modèle, moteur, année),
//! codes défaut, calculateurs, puces mémoire, clés/antidémarrage, outils, références, mesures.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex as FRegex;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::textnorm::{fold, fold_with_map, CharIndex};

static VEH_JSON: &str = include_str!("../assets/data/vehicles.json");

#[derive(Deserialize)]
struct VehData {
    makes: Vec<(String, String, String)>,
    engine_codes: String,
    engine_tech: String,
}

static VEH: LazyLock<VehData> = LazyLock::new(|| serde_json::from_str(VEH_JSON).expect("vehicles.json"));

use crate::bregex::BRegex as BoundedAlt;

static SEP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\-]+").unwrap());

static DIGIT_TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:i|ix|id\.)\d").unwrap());

/// Forme d'affichage d'un modèle : « grand c4 picasso » -> « Grand C4 Picasso », « i10 », « 320d ».
pub fn display_model(canon: &str) -> String {
    let mut out = Vec::new();
    for tok in canon.split_whitespace() {
        let first = tok.chars().next().unwrap();
        if first.is_numeric() {
            out.push(tok.to_string());
        } else if DIGIT_TOKEN.is_match(tok) {
            out.push(tok.to_string());
        } else if tok.chars().any(|c| c.is_numeric()) || tok.chars().count() <= 2 {
            out.push(tok.to_uppercase());
        } else {
            let mut s: String = first.to_uppercase().collect();
            s.push_str(&tok[first.len_utf8()..]);
            out.push(s);
        }
    }
    out.join(" ")
}

#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
pub struct MakeEntry {
    pub name: String,
    pub models: Vec<(String, bool)>,
    pub model_rx: Option<BoundedAlt>,
}

pub struct VehicleIndex {
    pub makes: Vec<MakeEntry>,
    pub make_pos: HashMap<String, usize>,
    /// (alias replié, marque), dans l'ordre d'insertion du dictionnaire Python
    pub alias_list: Vec<(String, String)>,
    pub alias_to_make: HashMap<String, String>,
    pub alias_rx: BoundedAlt,
    pub model_to_makes: HashMap<String, Vec<(String, bool)>>,
    pub model_display: HashMap<(String, String), String>,
    pub unamb_rx: BoundedAlt,
}

impl VehicleIndex {
    fn new() -> Self {
        let mut makes = Vec::new();
        let mut make_pos = HashMap::new();
        let mut alias_items: Vec<(String, String)> = Vec::new();
        let mut model_to_makes: HashMap<String, Vec<(String, bool)>> = HashMap::new();
        let mut model_order: Vec<String> = Vec::new();
        let mut model_display = HashMap::new();
        for (make, aliases, models) in VEH.makes.iter() {
            let mut mods: Vec<(String, bool)> = Vec::new();
            for m in models.split(',') {
                let m = m.trim();
                if m.is_empty() {
                    continue;
                }
                let amb = m.starts_with('?');
                let m = m.trim_start_matches('?');
                let (m, canon) = match m.split_once('=') {
                    Some((a, b)) => (a.trim(), b.trim()),
                    None => (m, m),
                };
                let mf = fold(m);
                mods.push((mf.clone(), amb));
                if !model_to_makes.contains_key(&mf) {
                    model_order.push(mf.clone());
                }
                model_to_makes.entry(mf.clone()).or_default().push((make.clone(), amb));
                model_display.insert((make.clone(), mf), display_model(&fold(canon)));
            }
            let model_rx = if mods.is_empty() {
                None
            } else {
                let mut sorted: Vec<&(String, bool)> = mods.iter().collect();
                sorted.sort_by(|a, b| b.0.chars().count().cmp(&a.0.chars().count()));
                let names: Vec<String> = sorted.into_iter().map(|(m, _)| m.clone()).collect();
                Some(BoundedAlt::names(&names))
            };
            make_pos.insert(make.clone(), makes.len());
            makes.push(MakeEntry { name: make.clone(), models: mods, model_rx });
            for a in aliases.split(',') {
                let a = fold(a.trim());
                if !a.is_empty() {
                    alias_items.push((a, make.clone()));
                }
            }
        }
        alias_items.sort_by(|a, b| b.0.chars().count().cmp(&a.0.chars().count()));
        let mut alias_list: Vec<(String, String)> = Vec::new();
        let mut alias_to_make = HashMap::new();
        for (a, m) in &alias_items {
            match alias_list.iter_mut().find(|(x, _)| x == a) {
                Some(e) => e.1 = m.clone(),
                None => alias_list.push((a.clone(), m.clone())),
            }
            alias_to_make.insert(a.clone(), m.clone());
        }
        let alias_names: Vec<String> = alias_items.iter().map(|(a, _)| a.clone()).collect();
        let alias_rx = BoundedAlt::names(&alias_names);
        let mut unamb: Vec<String> =
            model_order.into_iter().filter(|m| model_to_makes[m].iter().any(|(_, amb)| !amb)).collect();
        unamb.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
        let unamb_rx = BoundedAlt::names(&unamb);
        VehicleIndex { makes, make_pos, alias_list, alias_to_make, alias_rx, model_to_makes, model_display, unamb_rx }
    }

    pub fn make(&self, name: &str) -> Option<&MakeEntry> {
        self.make_pos.get(name).map(|&i| &self.makes[i])
    }

    pub fn display(&self, make: &str, model_folded: &str) -> String {
        let key = SEP_RE.replace_all(model_folded, " ").trim().to_string();
        for k in [model_folded, key.as_str()] {
            if let Some(d) = self.model_display.get(&(make.to_string(), k.to_string())) {
                return d.clone();
            }
        }
        display_model(&key)
    }
}

pub static VI: LazyLock<VehicleIndex> = LazyLock::new(VehicleIndex::new);

pub fn vehicle_index() -> &'static VehicleIndex {
    &VI
}

// Génération / phase après le modèle : « Golf 4 », « Clio III », « Megane 2 », « Golf mk7 », « Corsa D »
static GEN_RX: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(r"(?i)^[\s\-]?(mk\s?[1-9]|[1-9](?![\d.,])|iv|v?i{1,3}|v)(?![\w])").unwrap()
});
static GEN_LETTER_RX: LazyLock<FRegex> = LazyLock::new(|| FRegex::new(r"^\s([a-f])(?![\w])").unwrap());

fn tech_makes(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "hdi" | "ehdi" | "bluehdi" => &["Peugeot", "Citroën", "DS"],
        "thp" => &["Peugeot", "Citroën", "DS", "Mini"],
        "puretech" => &["Peugeot", "Citroën", "DS", "Opel"],
        "vti" => &["Peugeot", "Citroën"],
        "dci" => &["Renault", "Dacia", "Nissan"],
        "tce" => &["Renault", "Dacia"],
        "tdi" | "fsi" => &["Volkswagen", "Audi", "Seat", "Skoda"],
        "tsi" => &["Volkswagen", "Seat", "Skoda"],
        "tfsi" => &["Audi", "Volkswagen", "Seat", "Skoda"],
        "cdti" => &["Opel", "Chevrolet"],
        "cdi" => &["Mercedes-Benz", "Smart"],
        "tdci" => &["Ford"],
        "jtd" | "multijet" => &["Fiat", "Alfa Romeo", "Lancia"],
        "jtdm" => &["Fiat", "Alfa Romeo"],
        "crdi" => &["Hyundai", "Kia"],
        "d4d" => &["Toyota"],
        "ivtec" | "idtec" | "ictdi" => &["Honda"],
        "did" => &["Mitsubishi"],
        "skyactiv" => &["Mazda"],
        "ecoboost" => &["Ford"],
        "ecotec" => &["Opel", "Chevrolet"],
        _ => return None,
    })
}

static ENGINE_DISP_RX: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(&format!(
        r"(?i)(?<![\w.,])([0-9])[.,]([0-9])\s?(?:l\b|litre|liter)?\s?({})?(?![\w])",
        VEH.engine_tech
    ))
    .unwrap()
});
static ENGINE_TECH_RX: LazyLock<FRegex> =
    LazyLock::new(|| FRegex::new(&format!(r"(?i)(?<![\w])({})(?![\w])", VEH.engine_tech)).unwrap());
static ENGINE_CODE_RX: LazyLock<FRegex> =
    LazyLock::new(|| FRegex::new(&format!(r"(?<![\w])({})(?![\w])", VEH.engine_codes)).unwrap());
static YEAR_RX: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(r"(?i)(?<![\w.,/\-])((?:19[89]\d|20[0-3]\d))(?![\w.,]\d)(?!\s?(?:rpm|tr|km|cc|cm3|€|\$|da|dzd|ohm))")
        .unwrap()
});
static STRONG_TECH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:TDI|TFSI|TSI|FSI|e-?HDI|HDI|BlueHDI|dCi|CDTI|CRDi|CDI|TDCi|JTDm?|MultiJet|M-?Jet|D-?4D|i-?VTEC|VTEC|i-?DTEC|i-?CTDi|DI-?D|DID|TDV6|TDV8|SDV6|VTi|THP|PureTech|TCe|EcoBoost|Ecotec|SKYACTIV(?:-?[DG])?|CRD|SDI|GTI|GTD|T-?Jet|BlueTEC|BlueMotion|16V|8V|V6|V8|GPL|LPG)$",
    )
    .unwrap()
});
static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]").unwrap());

fn generation(folded: &str, end_pos: usize, make: &str) -> Option<String> {
    let rest = crate::textnorm::take_chars(&folded[end_pos..], 8);
    if let Ok(Some(c)) = GEN_RX.captures(rest) {
        let g = c.get(1).unwrap().as_str().replace(' ', "");
        return Some(if g.chars().all(|c| c.is_ascii_digit()) { g } else { g.to_uppercase() });
    }
    if make == "Opel" {
        if let Ok(Some(c)) = GEN_LETTER_RX.captures(rest) {
            return Some(c.get(1).unwrap().as_str().to_uppercase());
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Vehicle {
    pub make: String,
    pub model: Option<String>,
    pub engine: Option<String>,
    pub year: Option<String>,
    pub label: String,
}

fn unique_push(v: &mut Vec<String>, s: &str) {
    if !v.iter().any(|x| x == s) {
        v.push(s.to_string());
    }
}

/// Véhicule mentionné dans `text` (`context` : titre du sujet, catégorie du forum…).
pub fn find_vehicle(text: &str, context: &str) -> Option<Vehicle> {
    if text.is_empty() && context.is_empty() {
        return None;
    }
    let vi = &*VI;
    let full = text;
    let fm = fold_with_map(full);
    let f = fm.folded.as_str();
    let fctx = fold(context);
    let ci = CharIndex::new(full);

    let mut makes_in_text: Vec<(usize, String)> = Vec::new(); // (pos repliée, marque)
    for (s, e) in vi.alias_rx.find_iter(f) {
        let g = &f[s..e];
        let mk = vi.alias_to_make.get(&g.replace('-', " ")).or_else(|| vi.alias_to_make.get(g));
        if let Some(mk) = mk {
            makes_in_text.push((s, mk.clone()));
        }
    }
    let mut ctx_makes: Vec<String> = Vec::new();
    for (s, e) in vi.alias_rx.find_iter(&fctx) {
        if let Some(mk) = vi.alias_to_make.get(&fctx[s..e]) {
            unique_push(&mut ctx_makes, mk);
        }
    }
    // (position d'origine en caractères, marque, modèle replié, fin repliée)
    let mut candidates: Vec<(usize, String, String, Option<usize>)> = Vec::new();
    let mut seen_makes: Vec<String> = Vec::new();
    for (_, mk) in &makes_in_text {
        unique_push(&mut seen_makes, mk);
    }
    for mk in &ctx_makes {
        unique_push(&mut seen_makes, mk);
    }
    let opos_of = |fpos: usize| ci.char_of(fm.orig_start(fpos));
    for mk in &seen_makes {
        let Some(entry) = vi.make(mk) else { continue };
        let Some(rx) = &entry.model_rx else { continue };
        for (s, e) in rx.find_iter(f) {
            candidates.push((opos_of(s), mk.clone(), f[s..e].to_string(), Some(e)));
        }
    }
    if candidates.is_empty() {
        for (s, e) in vi.unamb_rx.find_iter(f) {
            let model = &f[s..e];
            let key = SEP_RE.replace_all(model, " ").to_string();
            let lst = vi
                .model_to_makes
                .get(&key)
                .filter(|l| !l.is_empty())
                .or_else(|| vi.model_to_makes.get(model));
            let owners: Vec<&String> =
                lst.map(|l| l.iter().filter(|(_, amb)| !amb).map(|(m, _)| m).collect()).unwrap_or_default();
            if let Some(o) = owners.first() {
                candidates.push((opos_of(s), (*o).clone(), model.to_string(), Some(e)));
            }
        }
    }
    if candidates.is_empty() {
        // modèle ambigu + technologie moteur caractéristique (ex. « 307 HDi », « 206 1.4 hdi »)
        let mut it = ENGINE_TECH_RX.captures_iter(full);
        while let Some(Ok(t)) = it.next() {
            let g = t.get(1).unwrap();
            let key = NON_ALNUM.replace_all(&fold(g.as_str()), "").to_string();
            let Some(mks) = tech_makes(&key) else { continue };
            let tstart = ci.char_of(g.start());
            let wstart_c = tstart.saturating_sub(25);
            let wstart_b = ci.byte_of(wstart_c);
            let window = fold(&full[wstart_b..t.get(0).unwrap().start().max(wstart_b)]);
            for mk in mks {
                let Some(entry) = vi.make(mk) else { continue };
                let Some(rx) = &entry.model_rx else { continue };
                let found = rx.find_iter(&window);
                if let Some(&(s, e)) = found.last() {
                    let off = window[..s].chars().count();
                    candidates.push((wstart_c + off, mk.to_string(), window[s..e].to_string(), None));
                    break;
                }
            }
            if !candidates.is_empty() {
                break;
            }
        }
    }
    let mut make: Option<String> = None;
    let mut model: Option<String> = None;
    let mut opos: Option<usize> = None;
    if !candidates.is_empty() {
        candidates.sort_by_key(|c| c.0);
        let (p, mk, model_f, fend) = candidates[0].clone();
        let mut m = vi.display(&mk, &model_f);
        let last_has_digit = m.split_whitespace().last().is_some_and(|w| w.chars().any(|c| c.is_numeric()));
        if let Some(fe) = fend {
            if !last_has_digit {
                if let Some(g) = generation(f, fe, &mk) {
                    m = format!("{m} {g}");
                }
            }
        }
        opos = Some(p);
        make = Some(mk);
        model = Some(m);
    } else if let Some((p, mk)) = makes_in_text.first() {
        opos = Some(opos_of(*p));
        make = Some(mk.clone());
    } else if let Some(mk) = ctx_makes.first() {
        make = Some(mk.clone());
    }
    let make = make?;
    // Moteur
    let o_pos = opos.unwrap_or(0) as i64;
    let mut best: Option<(i64, String)> = None;
    let mut it = ENGINE_DISP_RX.captures_iter(full);
    while let Some(Ok(m)) = it.next() {
        let tech = m.get(3).map(|x| x.as_str());
        let start_c = ci.char_of(m.get(0).unwrap().start()) as i64;
        let dist = (start_c - o_pos).abs();
        let strong = tech.is_some_and(|t| STRONG_TECH.is_match(t));
        if tech.is_some() && !strong && dist > 40 {
            continue;
        }
        if tech.is_none() && dist > 40 {
            continue;
        }
        let score = dist - if strong { 100 } else { 0 };
        if best.as_ref().is_none_or(|b| score < b.0) {
            let disp = format!("{}.{}", m.get(1).unwrap().as_str(), m.get(2).unwrap().as_str());
            let label = if strong { format!("{disp} {}", fmt_tech(tech.unwrap())) } else { disp };
            best = Some((score, label));
        }
    }
    let engine = if let Some((_, l)) = best {
        Some(l)
    } else if let Ok(Some(mc)) = ENGINE_CODE_RX.captures(full) {
        Some(mc.get(1).unwrap().as_str().to_string())
    } else if let Ok(Some(mt)) = ENGINE_TECH_RX.captures(full) {
        let t = mt.get(1).unwrap().as_str();
        if STRONG_TECH.is_match(t) {
            Some(fmt_tech(t))
        } else {
            None
        }
    } else {
        None
    };
    // Année : proche de la mention du véhicule
    let mut best_y: Option<(i64, String)> = None;
    let mut it = YEAR_RX.captures_iter(full);
    while let Some(Ok(m)) = it.next() {
        let y = m.get(1).unwrap().as_str();
        if model.as_deref() == Some(y) {
            continue;
        }
        let d = (ci.char_of(m.get(0).unwrap().start()) as i64 - o_pos).abs();
        if d <= 80 && best_y.as_ref().is_none_or(|b| d < b.0) {
            best_y = Some((d, y.to_string()));
        }
    }
    let year = best_y.map(|b| b.1);
    let mut parts = vec![make.clone()];
    if let Some(m) = &model {
        parts.push(m.clone());
    }
    if let Some(e) = &engine {
        parts.push(e.clone());
    }
    let label = parts.join(" ") + &year.as_ref().map(|y| format!(" ({y})")).unwrap_or_default();
    Some(Vehicle { make, model, engine, year, label })
}

pub fn fmt_tech(t: &str) -> String {
    let k = NON_ALNUM.replace_all(&fold(t), "").to_string();
    let v = match k.as_str() {
        "hdi" => "HDi",
        "ehdi" => "e-HDi",
        "bluehdi" => "BlueHDi",
        "dci" => "dCi",
        "tdi" => "TDI",
        "tsi" => "TSI",
        "tfsi" => "TFSI",
        "fsi" => "FSI",
        "cdti" => "CDTi",
        "cdi" => "CDI",
        "tdci" => "TDCi",
        "crdi" => "CRDi",
        "jtd" => "JTD",
        "jtdm" => "JTDm",
        "multijet" => "MultiJet",
        "d4d" => "D-4D",
        "puretech" => "PureTech",
        "tce" => "TCe",
        "thp" => "THP",
        "vti" => "VTi",
        "ecoboost" => "EcoBoost",
        "bluetec" => "BlueTEC",
        _ => {
            return if t.chars().count() <= 4 { t.to_uppercase() } else { t.to_string() };
        }
    };
    v.to_string()
}

// --------------------------------------------------------------------------------------
// Informations techniques importantes (catégories colorées dans l'interface)
// --------------------------------------------------------------------------------------
const TOOLS_CI: &[&str] = &[
    r"K-?TAG", r"KESS\s?(?:V[23]|3)?", r"Kess3", r"MPPS(?:\s?V\d+)?", r"Galletto(?:\s?\d+)?", r"BDM\s?100",
    r"FG\s?Tech", r"FGTech", r"PCM\s?Flash", r"PCMflash", r"CMD\s?Flash", r"Autotuner", r"Magic\s?Motorsport",
    r"Flex\s?Magic", r"Byteshooter", r"Dimsport", r"New\s?Trasdata", r"Trasdata", r"Alientech", r"X-?PROG(?:-?M)?",
    r"VVDI\s?(?:2|Prog|Key\s?Tool|MB|BIM\s?Tool|Mini)?", r"Key\s?Tool\s?(?:Max|Plus)", r"UPA(?:\s?USB)?",
    r"Orange\s?5", r"Carprog", r"R270", r"CG\s?Pro", r"CGDI(?:\s?(?:MB|BMW|Prog))?", r"Autel", r"IM508", r"IM608",
    r"MaxiSys", r"MaxiIM", r"X-?431", r"Thinkdiag", r"DS150E?", r"Autocom", r"WoW\s?Snooper", r"Lexia(?:\s?3)?",
    r"PP2000", r"DiagBox", r"Can\s?Clip", r"DDT4ALL", r"Renolink", r"VCDS", r"VAG-?COM", r"ODIS(?:-?[SE])?",
    r"VAS\s?\d{4}", r"VAS\s?PC", r"Xentry", r"Star\s?Diagnosis", r"SD\s?Connect", r"ISTA(?:\+|-[DP])?", r"INPA",
    r"E-?Sys", r"NCS\s?Expert", r"BimmerCode", r"Techstream", r"GDS2", r"FORScan", r"Tech\s?2", r"MDI\s?2?",
    r"Abrites", r"AVDI", r"Lonsdor(?:\s?K518\w*)?", r"K518\w*", r"Xhorse", r"Zed-?Full", r"Smart\s?Pro",
    r"MVP\s?Pro", r"T-?Code", r"WinOLS", r"ECM\s?Titanium", r"Swiftec", r"TunerPro", r"ECUFlash", r"EcuTek",
    r"HP\s?Tuners", r"EFILive", r"Ross-?Tech", r"OBDeleven", r"ELM\s?327", r"J2534", r"Mongoose", r"Tactrix",
    r"Openport", r"Scanmatik", r"PicoScope", r"Jaltest", r"TEXA(?:\s?IDC\d)?", r"KTS\s?\d{3}", r"mega\s?macs",
    r"Hella\s?Gutmann", r"Topdon", r"Xtool", r"Foxwell", r"ThinkCar", r"iCarsoft", r"OBDStar", r"Yanhua",
    r"(?:Mini\s?)?ACDP", r"Digimaster", r"Carista", r"ECU\s?Safe", r"Immo\s?Universal\s?Decoding", r"Launch\s?X-?431",
    r"CH341A?", r"TL866\w*", r"T48", r"RT809\w*", r"Ktag", r"Kess",
];
const TOOLS_CS: &[&str] = &[
    r"CLIP", r"DAS", r"IDS", r"Tango", r"Launch", r"Delphi", r"Carly", r"Zeus", r"Verus", r"Modis", r"Solus",
    r"Snap-?on", r"Bosch\s?KTS", r"GDS", r"MPM",
];

static CATEGORIES: LazyLock<Vec<(&'static str, FRegex, bool)>> = LazyLock::new(|| {
    let tools_ci = format!(r"(?i)(?<![\w])(?:{})(?![\w])", TOOLS_CI.join("|"));
    let tools_cs = format!(r"(?<![\w])(?:{})(?![\w])", TOOLS_CS.join("|"));
    let raw: Vec<(&str, String)> = vec![
        ("dtc", r"(?i)(?<![\w-])(?:[PCBU][0-3][0-9A-F]{3}(?:-[0-9A-F]{2})?|DF\d{3}|DTC\s?\d{4,5})(?![\w])".into()),
        ("dtc", r"(?i)\b(?:code|defaut|défaut|fault|error|erreur|fehler)\s(?:VAG\s)?(?P<v>\d{5})(?![\w])".into()),
        ("ecu", concat!(
            r"(?<![\w])(?:EDC\s?1[5-7][A-Z]{0,3}\d{0,3}(?:\.\d+)?|MED\s?\d{1,2}(?:\.\d+){0,3}|MEV[D]?\s?\d{1,2}(?:\.\d+){0,3}|",
            r"ME\s?\d{1,2}(?:\.\d+){1,3}|ME7\w*|MG1[A-Z]{0,2}\d{0,3}|MD1[A-Z]{0,2}\d{0,3}|SIMOS\s?\d{1,2}(?:\.\d+)?|",
            r"SID\s?\d{3}|SIM\s?\d{3,4}|SIM2K[-\s]?\d+|PCR\s?2\.1|PPD\s?1\.\d|EMS\s?\d{4}|MSD\s?\d{2}|MSV\s?\d{2}|",
            r"DCM\s?\d(?:\.\d+)?[A-Z]?|DDCR|IAW\s?[0-9][0-9A-Z]{1,4}|MJD\s?\d[A-Z0-9]{1,3}|[78]GMF|8GMK|",
            r"MM\s?\d{1,2}[A-Z]{1,3}|DME\s?(?:MS\s?)?\d{1,2}(?:\.\d+)?|DDE\s?\d(?:\.\d+)?|MSS\s?\d{2}|MEVD\s?\d{2}(?:\.\d+)?|",
            r"CRD\s?[23](?:\.\d+)?|ME9(?:\.\d)?|M7\.9\.\d|MP7\.\d|ME17\.\d+(?:\.\d+)?|J34P|S2000|SH705\w*|VD56\.\d|",
            r"MT\s?(?:20U|22\.1|38|60|80|86|92)\w*|E8[37]|E98|E3[89]|E40|E67|E78|E92|T8[37]|T4[23])(?![\w])"
        ).into()),
        ("ecu", concat!(
            r"(?i)(?<![\w])(?:Bosch|Siemens|Continental|Delphi|Denso|Magneti\s?Marelli|Marelli|Valeo|Sagem|Visteon|Hitachi|",
            r"Kefico|Transtron|Keihin|Lucas|Motorola)\s?(?:EDC|MED|ME|SID|SIM|DCM|IAW|MJD|MT|PCR|EMS)[\w.\-]*"
        ).into()),
        ("part", concat!(
            r"(?<![\w])(?:0\s?2[68]1\s?\d{3}\s?\d{3}|5W[SK]\s?\d{4,5}|A2C\d{8,9}|[0-9][A-Z0-9]{2}\s?9(?:0[67]|1[0-9]|20|37|59|62)",
            r"\s?\d{3}\s?[A-Z]{0,3}|96\d{2}\s?\d{3}\s?\d{2}(?:\s?80)?|8200\s?\d{3}\s?\d{3}|237[0-9]{2}\s?-?\s?[0-9A-Z]{5}|",
            r"28\d{6}|275\d{3}-\d{4}|MB\d{6}-\d{4}|89661-\w{5})(?![\w])"
        ).into()),
        ("chip", concat!(
            r"(?i)(?<![\w])(?:24C(?:01|02|04|08|16|32|64|128|256|512)[A-Z]?|24LC\d{2,3}|93C(?:46|56|66|76|86)[A-Z]?|",
            r"93LC\d{2}[A-Z]?|M?95(?:010|020|040|080|160|320|640|128|256|512|M01|M02|P08)|M?35080\w*|35160\w*|",
            r"160D0\w*|080D0\w*|TC17\d{2}\w*|TC2\d{2}\w*|TC3\d{2}\w*|SAK-TC\w+|MPC5\d{2,3}\w*|SPC5\d{2,4}\w*|",
            r"MC9S12\w+|S9S12\w+|9S12\w+|MC68HC\w+|68HC\d+\w*|HC(?:08|11|12)\w*|9S08\w+|ST10F\w+|ST10\w+|R5F\w+|",
            r"V850\w*|UPD70F\w+|D70F\w+|M37\d{3}\w*|MB91\w+|MB9\w+|SH7\d{3}\w*|PCF79\d{2}\w*|ATMEGA\d+\w*|",
            r"PIC\d{2}[A-Z]\d+\w*|S12XE\w*|XC2\d{3}\w*|C167\w*|ADuC\w+|0L01Y|1L59W|2M25J|0L15Y|1K79X|5M48H|3K91D|",
            r"912D60|912DG128|912DT128|9S12DG\w+|H8S?/\d+\w*)(?![\w])"
        ).into()),
        ("immo", concat!(
            r"(?i)(?<![\w])(?:ID\s?(?:4[0-9]|1[0-3]|33|60|63|70|73|8A|88)|4D\s?(?:6[0-9]|70)|HITAG\s?(?:2|3|PRO|AES)|",
            r"MEGAMOS(?:\s?CRYPTO)?(?:\s?(?:AES|48))?|DST\s?(?:40|80|AES)|EWS\s?[1-4]|CAS\s?[1-4]\+?|KESSY|",
            r"immo\s?(?:off|box|1|2|3|4|5)|code\s?pin|pin\s?code|CS\s?code|SKC|ELV|ESL|transpond(?:eur|er)s?|",
            r"antid[ée]marrage|anti-d[ée]marrage|immobili[sz]er|immobilizador|immobilizzatore|Wegfahrsperre|",
            r"иммобилайзер|immobiliser|IMMO)(?![\w])"
        ).into()),
        ("tool", tools_ci),
        ("tool", tools_cs),
        ("measure", concat!(
            r"(?<![\w.,])\d+(?:[.,]\d+)?\s?(?:mV|kV|V|mA|A|Ω|ohms?|kΩ|k?ohms|bars?|psi|kPa|hPa|Nm|°C|ms|Hz|kHz|MHz|rpm|",
            r"tr/min|tr\.min|µF|uF|nF|pF)(?![\w])"
        ).into()),
    ];
    raw.into_iter()
        .map(|(cat, rx)| {
            let has_v = rx.contains("(?P<v>");
            (cat, FRegex::new(&rx).unwrap_or_else(|e| panic!("{cat}: {e}")), has_v)
        })
        .collect()
});

pub fn category_label(cat: &str) -> &'static str {
    match cat {
        "dtc" => "Code défaut",
        "ecu" => "Calculateur",
        "part" => "Référence",
        "chip" => "Puce / mémoire",
        "immo" => "Clé / antidémarrage",
        "tool" => "Outil / logiciel",
        "measure" => "Mesure",
        "vehicle" => "Véhicule",
        _ => "",
    }
}

pub const CATEGORY_KEYS: [&str; 8] = ["dtc", "ecu", "part", "chip", "immo", "tool", "measure", "vehicle"];

static GENERIC_IMMO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:antid[ée]marrage|anti-d[ée]marrage|immobili[sz]er|immobilizador|immobilizzatore|wegfahrsperre|иммобилайзер|immo|transpond\w*)$").unwrap()
});

pub type Span = (usize, usize, &'static str);

/// Liste de (début, fin, catégorie) des informations importantes dans `text` (octets).
pub fn find_spans(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    if text.is_empty() {
        return spans;
    }
    for (cat, rx, has_v) in CATEGORIES.iter() {
        let mut it = rx.captures_iter(text);
        while let Some(Ok(c)) = it.next() {
            let m = if *has_v { c.name("v") } else { c.get(0) };
            if let Some(m) = m {
                if m.end() > m.start() {
                    spans.push((m.start(), m.end(), *cat));
                }
            }
        }
    }
    spans
}

static WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Catégorie -> valeurs uniques (pour les étiquettes des résultats), dans l'ordre d'apparition.
pub fn find_tags(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (s, e, cat) in find_spans(text) {
        let val = WS.replace_all(&text[s..e], " ").trim().to_string();
        if cat == "immo" && GENERIC_IMMO.is_match(&val) {
            continue;
        }
        if cat == "measure" {
            continue;
        }
        let key = if matches!(cat, "dtc" | "ecu" | "chip" | "part" | "immo") { val.to_uppercase() } else { val };
        let idx = match out.iter().position(|(c, _)| c == cat) {
            Some(i) => i,
            None => {
                out.push((cat.to_string(), Vec::new()));
                out.len() - 1
            }
        };
        let lst = &mut out[idx].1;
        if !lst.contains(&key) && lst.len() < 12 {
            lst.push(key);
        }
    }
    out
}

/// Positions des mentions de la marque / du modèle du véhicule détecté (octets du texte d'origine).
pub fn vehicle_spans(text: &str, make: Option<&str>, model: Option<&str>) -> Vec<Span> {
    let mut spans = Vec::new();
    if text.is_empty() || (make.is_none() && model.is_none()) {
        return spans;
    }
    let mut terms: Vec<String> = [make, model].into_iter().flatten().filter(|t| !t.is_empty()).map(str::to_string).collect();
    if let Some(mk) = make {
        for (a, m) in VI.alias_list.iter() {
            if m == mk && !terms.contains(a) {
                terms.push(a.clone());
            }
        }
    }
    let fm = fold_with_map(text);
    let mut seen: HashSet<String> = HashSet::new();
    for t in terms {
        let ft = fold(&t);
        if ft.chars().count() < 2 || !seen.insert(ft.clone()) {
            continue;
        }
        let ba = BoundedAlt::names(&[ft]);
        for (s, e) in ba.find_iter(&fm.folded) {
            spans.push((fm.orig_start(s), fm.orig_end(e), "vehicle"));
        }
    }
    spans
}

pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

/// HTML échappé où chaque segment reçoit les classes des repères qui le couvrent.
pub fn render(text: &str, spans: &[Span], max_len: Option<usize>) -> String {
    let text = match max_len {
        Some(m) if m > 0 => crate::textnorm::take_chars(text, m),
        _ => text,
    };
    let n = text.len();
    let valid: Vec<&Span> = spans
        .iter()
        .filter(|(s, e, _)| *s < *e && *e <= n && text.is_char_boundary(*s) && text.is_char_boundary(*e))
        .collect();
    if valid.is_empty() {
        return html_escape(text).replace('\n', "<br>");
    }
    let mut bounds: BTreeSet<usize> = BTreeSet::new();
    bounds.insert(0);
    bounds.insert(n);
    for (s, e, _) in &valid {
        bounds.insert(*s);
        bounds.insert(*e);
    }
    let points: Vec<usize> = bounds.into_iter().collect();
    let mut out = String::with_capacity(n * 2);
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let classes: BTreeSet<&str> =
            valid.iter().filter(|(s, e, _)| *s <= a && *e >= b).map(|(_, _, c)| *c).collect();
        let seg = html_escape(&text[a..b]).replace('\n', "<br>");
        if classes.is_empty() {
            out.push_str(&seg);
        } else {
            let cls = classes.iter().map(|c| format!("hl-{c}")).collect::<Vec<_>>().join(" ");
            out.push_str(&format!("<span class=\"{cls}\">{seg}</span>"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vehicle_and_tags() {
        let v = find_vehicle("Ma Golf 4 1.9 TDI ne démarre plus", "").unwrap();
        assert_eq!(v.make, "Volkswagen");
        assert!(v.model.as_deref().unwrap().starts_with("Golf"));
        let cats: HashSet<&str> =
            find_spans("Code P0335, calculateur EDC16C34, eeprom 24C02, 800 ohms").into_iter().map(|s| s.2).collect();
        for c in ["dtc", "ecu", "chip", "measure"] {
            assert!(cats.contains(c), "{c}");
        }
    }

    #[test]
    fn render_escapes() {
        let html = render("<b>P0335</b>", &[(3, 8, "dtc")], None);
        assert_eq!(html, "&lt;b&gt;<span class=\"hl-dtc\">P0335</span>&lt;/b&gt;");
    }
}
