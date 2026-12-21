//! Changed copies of original saves for testing the import
//! (`kjk import-original SAVE --test-save DIR --edits ...`, hidden): kinds of
//! data no save at hand holds yet, written as an original save would hold
//! them. The original save is never touched.

use std::path::{Path, PathBuf};

use fmt_odyssey::ResType;
use fmt_odyssey::erf::Erf;
use fmt_odyssey::gff::{Gff, GffStruct, GffValue};

use crate::lifecycle::Installer;

/// KOTOR II's companions by party number, as kjk's party screens list them.
const COMPANIONS: &[(u8, &str)] = &[
    (0, "p_atton"),
    (1, "p_baodur"),
    (2, "p_mand"),
    (3, "p_g0t0"),
    (4, "p_handmaiden"),
    (5, "p_hk47"),
    (6, "p_kreia"),
    (7, "p_mira"),
    (8, "p_t3m4"),
    (9, "p_visas"),
    (10, "p_hanharr"),
    (11, "p_disciple"),
];

/// KOTOR's companions by party number.
const COMPANIONS_K1: &[(u8, &str)] = &[
    (0, "p_bastilla"),
    (1, "p_cand"),
    (2, "p_carth"),
    (3, "p_hk47"),
    (4, "p_jolee"),
    (5, "p_juhani"),
    (6, "p_mission"),
    (7, "p_t3m4"),
    (8, "p_zaalbar"),
];

/// What the import read and what it could not carry, for the report.
pub struct Imported {
    pub id: String,
    pub root: PathBuf,
    pub notes: Vec<String>,
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn gff(bytes: &[u8], what: &str) -> Result<GffStruct, String> {
    Gff::parse(bytes).map(|gff| gff.root).map_err(|error| format!("{what}: {error}"))
}

fn text(value: Option<&GffValue>) -> String {
    match value {
        Some(GffValue::String(bytes) | GffValue::ResRef(bytes)) => fmt_odyssey::code_page(bytes),
        Some(GffValue::LocString(loc)) => loc
            .strings
            .first()
            .map(|(_, bytes)| fmt_odyssey::code_page(bytes))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The resources of an archive's bytes, by lowercase name and type.
fn entries(bytes: &[u8], what: &str) -> Result<Vec<(String, ResType, Vec<u8>)>, String> {
    let erf = Erf::parse(bytes).map_err(|error| format!("{what}: {error}"))?;
    Ok(erf
        .entries
        .iter()
        .filter_map(|entry| {
            let (start, size) = (entry.offset as usize, entry.size as usize);
            let data = bytes.get(start..start + size)?.to_vec();
            Some((entry.resref.to_ascii_lowercase(), entry.restype, data))
        })
        .collect())
}


/// The game the original save in `folder` is of: the one whose saves folder
/// holds it, else (a copy elsewhere) the one whose modules hold its area.
fn game_of(discovery: &vfs::Discovery, folder: &Path) -> vfs::Game {
    let has_area = |root: &Path| {
        let area = gff(&read(&folder.join("savenfo.res")).unwrap_or_default(), "savenfo.res")
            .map(|nfo| text(nfo.get("LASTMODULE")).to_ascii_lowercase())
            .unwrap_or_default();
        ["rim", "mod"].iter().any(|kind| root.join("modules").join(format!("{area}.{kind}")).is_file())
    };
    let kotor2 = discovery.get(vfs::Game::Kotor2);
    let kotor1 = (discovery.get(vfs::Game::Kotor1)).is_some_and(|install| {
        folder.starts_with(&install.root)
            || !kotor2.is_some_and(|kotor2| folder.starts_with(&kotor2.root)) && has_area(&install.root)
    });
    if kotor1 { vfs::Game::Kotor1 } else { vfs::Game::Kotor2 }
}

/// The installer of `game`, KOTOR or KOTOR II, for `import_with`.
pub fn installer(discovery: &vfs::Discovery, game: vfs::Game) -> Result<Installer, String> {
    let anims = std::sync::Arc::new(crate::stage::anims(discovery).0);
    Installer::new(discovery, game, anims)
}


/// The Force powers a test save's Jedi knows, by their `spells.2da` rows
/// (the same in both games): Burst of Speed, Cure and Force Push.
const TEST_POWERS: [u16; 3] = [8, 10, 23];
/// The class a test save's Jedi takes up: Jedi Guardian in both games.
const TEST_JEDI: i32 = 3;
/// The lightsaber a test save adds to the party's inventory, and its
/// `baseitems.2da` row.
const TEST_LIGHTSABER: (&str, i32) = ("g_w_lghtsbr01", 8);

/// A copy of the original save in `from`, written to `to` and changed by
/// `edits`, so that kinds of data no save at hand holds go through the
/// import: `jedi` makes the player a level 2 Jedi Guardian on top of its
/// class, knowing `TEST_POWERS`, with Force points; `lightsaber` puts
/// `TEST_LIGHTSABER` in the party's inventory. `companions` makes every
/// companion of the game available, the stand-ins of KOTOR II too, each
/// from its template where the save has none. The original is not touched.
pub fn test_save(discovery: &vfs::Discovery, from: &Path, to: &Path, edits: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| format!("{}: {error}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|error| format!("{}: {error}", from.display()))? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.is_file()
            && let Some(name) = path.file_name()
        {
            std::fs::copy(&path, to.join(name)).map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    let nfo = gff(&read(&to.join("savenfo.res"))?, "savenfo.res")?;
    let module = text(nfo.get("LASTMODULE")).to_ascii_lowercase();
    let mut resources = entries(&read(&to.join("SAVEGAME.sav"))?, "SAVEGAME.sav")?;
    for edit in edits {
        match edit.as_str() {
            "jedi" => {
                let at = (resources.iter())
                    .position(|(name, kind, _)| *name == module && *kind == ResType::SAV)
                    .ok_or_else(|| format!("SAVEGAME.sav has no archive of {module}"))?;
                let mut inner = entries(&resources[at].2, &module)?;
                let ifo_at = (inner.iter())
                    .position(|(_, kind, _)| *kind == ResType::IFO)
                    .ok_or("the module's archive has no Module.ifo")?;
                let mut ifo = Gff::parse(&inner[ifo_at].2).map_err(|error| format!("Module.ifo: {error}"))?;
                let player = list_mut(&mut ifo.root, "Mod_PlayerList")
                    .and_then(|players| players.first_mut())
                    .ok_or("Module.ifo names no player")?;
                make_jedi(player)?;
                inner[ifo_at].2 = ifo.write();
                resources[at].2 = fmt_odyssey::erf::write(fmt_odyssey::erf::ErfKind::Sav, &inner)?;
            }
            "lightsaber" => {
                let at = (resources.iter())
                    .position(|(name, kind, _)| name == "inventory" && *kind == ResType::RES)
                    .ok_or("SAVEGAME.sav has no inventory")?;
                let mut inventory = Gff::parse(&resources[at].2).map_err(|error| format!("inventory: {error}"))?;
                let items = list_mut(&mut inventory.root, "ItemList").ok_or("the inventory has no item list")?;
                let mut saber = items.first().cloned().ok_or("the inventory is empty")?;
                let (template, base) = TEST_LIGHTSABER;
                set(&mut saber, "TemplateResRef", |value| *value = GffValue::ResRef(template.into()));
                set(&mut saber, "Tag", |value| *value = GffValue::String(template.into()));
                set(&mut saber, "BaseItem", |value| *value = GffValue::Int(base));
                items.push(saber);
                resources[at].2 = inventory.write();
            }
            "companions" => add_companions(discovery, to, &module, &mut resources)?,
            other => return Err(format!("no test edit {other}: jedi, lightsaber or companions")),
        }
    }
    let archive = fmt_odyssey::erf::write(fmt_odyssey::erf::ErfKind::Sav, &resources)?;
    std::fs::write(to.join("SAVEGAME.sav"), archive).map_err(|error| format!("SAVEGAME.sav: {error}"))
}

/// The player as a level 2 Jedi Guardian on top of its first class,
/// knowing `TEST_POWERS`, with 20 Force points.
fn make_jedi(player: &mut GffStruct) -> Result<(), String> {
    let classes = list_mut(player, "ClassList").ok_or("the player has no class list")?;
    let mut jedi = classes.first().cloned().ok_or("the player has no class")?;
    set(&mut jedi, "Class", |value| *value = GffValue::Int(TEST_JEDI));
    set(&mut jedi, "ClassLevel", |value| *value = GffValue::Short(2));
    let power = |row: u16| GffStruct {
        id: 3,
        fields: vec![
            field("Spell", GffValue::Word(row)),
            field("SpellFlags", GffValue::Byte(1)),
            field("SpellMetaMagic", GffValue::Byte(0)),
        ],
    };
    jedi.fields.retain(|field| field.label.as_slice() != b"KnownList0");
    jedi.fields.push(field("KnownList0", GffValue::List(TEST_POWERS.iter().map(|&row| power(row)).collect())));
    classes.push(jedi);
    for label in ["ForcePoints", "MaxForcePoints", "CurrentForce"] {
        if !set(player, label, |value| *value = GffValue::Short(20)) {
            player.fields.push(field(label, GffValue::Short(20)));
        }
    }
    Ok(())
}

fn field(label: &str, value: GffValue) -> fmt_odyssey::gff::GffField {
    fmt_odyssey::gff::GffField { label: label.as_bytes().to_vec(), value }
}

/// The list `label` of `of`, to change.
fn list_mut<'a>(of: &'a mut GffStruct, label: &str) -> Option<&'a mut Vec<GffStruct>> {
    of.fields.iter_mut().find(|field| field.label.as_slice() == label.as_bytes()).and_then(|field| match &mut field.value {
        GffValue::List(list) => Some(list),
        _ => None,
    })
}

/// Changes the field `label` of `of` by `change`; false when it has none.
fn set(of: &mut GffStruct, label: &str, change: impl FnOnce(&mut GffValue)) -> bool {
    match of.fields.iter_mut().find(|field| field.label.as_slice() == label.as_bytes()) {
        Some(field) => {
            change(&mut field.value);
            true
        }
        None => false,
    }
}

/// Every companion of the save's game available (`test_save`): its party
/// table's entry marked, and its creature from its template where the save
/// holds none.
fn add_companions(
    discovery: &vfs::Discovery,
    save: &Path,
    module: &str,
    resources: &mut Vec<(String, ResType, Vec<u8>)>,
) -> Result<(), String> {
    let game = game_of(discovery, save);
    let companions = if game == vfs::Game::Kotor1 { COMPANIONS_K1 } else { COMPANIONS };
    let resolver = installer(discovery, game)?.resolver(module)?;
    let path = save.join("PARTYTABLE.res");
    let mut table = Gff::parse(&read(&path)?).map_err(|error| format!("PARTYTABLE.res: {error}"))?;
    let entries = list_mut(&mut table.root, "PT_AVAIL_NPCS").ok_or("the party table lists no companions")?;
    let blank = entries.first().cloned().ok_or("the party table lists no companions")?;
    for &(number, template) in companions {
        let at = usize::from(number);
        while entries.len() <= at {
            entries.push(blank.clone());
        }
        for label in ["PT_NPC_AVAIL", "PT_NPC_SELECT"] {
            if !set(&mut entries[at], label, |value| *value = GffValue::Byte(1)) {
                entries[at].fields.push(field(label, GffValue::Byte(1)));
            }
        }
        let name = format!("availnpc{number}");
        if !resources.iter().any(|(resref, kind, _)| *resref == name && *kind == ResType::UTC) {
            let creature = resolver
                .read(template, ResType::UTC)
                .ok_or_else(|| format!("no template {template}"))?;
            resources.push((name, ResType::UTC, creature));
        }
    }
    std::fs::write(&path, table.write()).map_err(|error| format!("PARTYTABLE.res: {error}"))
}
