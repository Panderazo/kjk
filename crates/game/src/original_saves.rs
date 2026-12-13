//! `kjk import-original`: a save of the original KOTOR II as a kjk save.
//! The original save's files fill a story (`saves::Story`), which is
//! restored in its module (`Story::restore`) and written as a save. The
//! original save is only read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fmt_odyssey::erf::Erf;
use fmt_odyssey::gff::{Gff, GffStruct, GffValue};
use fmt_odyssey::twoda::TwoDa;
use fmt_odyssey::ResType;
use saves::story::{StoryCharacter, StoryItem, StoryModule};
use saves::{Formats, Meta, Story};
use sim::Save;

use crate::lifecycle::{Installer, ItemSearch};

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

fn int(s: &GffStruct, label: &str) -> i64 {
    s.int(label).unwrap_or(0)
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

/// The story's globals: numbers (one signed byte each, in `CatNumber`'s
/// order) and booleans (one bit each, the highest bit first).
fn globals(root: &GffStruct) -> (BTreeMap<String, i32>, BTreeMap<String, bool>, BTreeMap<String, String>) {
    let names = |label: &str| -> Vec<String> {
        root.list(label).iter().map(|entry| text(entry.get("Name"))).collect()
    };
    let mut numbers = BTreeMap::new();
    let raw = |label: &str| match root.get(label) {
        Some(GffValue::Void(bytes)) => Some(bytes.as_slice()),
        _ => None,
    };
    if let Some(values) = raw("ValNumber") {
        for (name, value) in names("CatNumber").into_iter().zip(values) {
            numbers.insert(name, i32::from(*value as i8));
        }
    }
    let mut booleans = BTreeMap::new();
    if let Some(bits) = raw("ValBoolean") {
        for (i, name) in names("CatBoolean").into_iter().enumerate() {
            let on = bits.get(i / 8).is_some_and(|byte| byte & (0x80 >> (i % 8)) != 0);
            booleans.insert(name, on);
        }
    }
    let mut strings = BTreeMap::new();
    let values = root.list("ValString");
    for (name, value) in names("CatString").into_iter().zip(values) {
        strings.insert(name, text(value.get("String")));
    }
    (numbers, booleans, strings)
}

/// The template of an `upgrade.2da` row, lowercased.
struct Upgrades(Option<TwoDa>);

impl Upgrades {
    fn template(&self, row: i64) -> Option<String> {
        let table = self.0.as_ref()?;
        let row = usize::try_from(row).ok()?;
        table
            .text(row, "template")
            .filter(|t| !t.is_empty() && t != "****")
            .map(|t| t.to_ascii_lowercase())
    }
}

/// An item as the story keeps it; a save's item names no template, so its
/// tag stands for it.
fn item(s: &GffStruct, slot: Option<u8>, upgrades: &Upgrades) -> Option<StoryItem> {
    let template = {
        let from = text(s.get("TemplateResRef"));
        if from.is_empty() { text(s.get("Tag")) } else { from }
    }
    .to_ascii_lowercase();
    if template.is_empty() {
        return None;
    }
    let lightsaber = matches!(int(s, "BaseItem"), 8..=10);
    let mut fitted: Vec<String> = (0..6)
        .map(|n| upgrades.template(s.int(&format!("UpgradeSlot{n}")).unwrap_or(-1)).unwrap_or_default())
        .collect();
    // the colour is the template's
    if lightsaber {
        fitted[1].clear();
    }
    while fitted.last().is_some_and(String::is_empty) {
        fitted.pop();
    }
    Some(StoryItem {
        template,
        slot,
        stack: u16::try_from(int(s, "StackSize").max(1)).unwrap_or(1),
        charges: u8::try_from(int(s, "Charges").clamp(0, 255)).unwrap_or(0),
        upgrades: u32::try_from(int(s, "Upgrades").max(0)).unwrap_or(0),
        fitted,
        plot: s.get("Plot").map(|_| int(s, "Plot") != 0),
        droppable: s.get("Dropable").map(|_| int(s, "Dropable") != 0),
        identified: s.get("Identified").map(|_| int(s, "Identified") != 0),
        non_equippable: s.get("NonEquippable").map(|_| int(s, "NonEquippable") != 0),
    })
}

/// What a creature wears: each `Equip_ItemList` struct's id is its slot's bit.
fn worn(creature: &GffStruct, upgrades: &Upgrades) -> Vec<StoryItem> {
    creature
        .list("Equip_ItemList")
        .iter()
        .filter_map(|s| {
            let slot = (s.id != 0).then(|| s.id.trailing_zeros() as u8)?;
            item(s, Some(slot), upgrades)
        })
        .collect()
}

/// The points a creature shows: a save counts `current` against `base`, so
/// what the maximum adds over the base is added back.
fn shown(c: &GffStruct, current: &str, base: &str, max: &str) -> i32 {
    let max = int(c, max).max(0);
    let now = int(c, current) + (max - int(c, base)).max(0);
    i32::try_from(now.clamp(0, max)).unwrap_or(0)
}

/// The skill points a creature left unspent.
fn points(c: &GffStruct) -> u8 {
    u8::try_from(int(c, "SkillPoints").clamp(0, 255)).unwrap_or(0)
}

/// A creature of the save as the story keeps a character.
fn character(c: &GffStruct) -> StoryCharacter {
    let byte = |label: &str| u8::try_from(int(c, label).clamp(0, 255)).unwrap_or(0);
    let mut classes = Vec::new();
    let mut powers = Vec::new();
    for class in c.list("ClassList") {
        classes.push((
            u8::try_from(int(class, "Class")).unwrap_or(0),
            u8::try_from(int(class, "ClassLevel")).unwrap_or(0),
        ));
        for power in class.list("KnownList0") {
            if let Ok(row) = u16::try_from(int(power, "Spell")) {
                if !powers.contains(&row) {
                    powers.push(row);
                }
            }
        }
    }
    let mut skills = [0u8; 8];
    for (rank, skill) in skills.iter_mut().zip(c.list("SkillList")) {
        *rank = u8::try_from(int(skill, "Rank").clamp(0, 255)).unwrap_or(0);
    }
    let feats = c
        .list("FeatList")
        .iter()
        .filter_map(|feat| u16::try_from(int(feat, "Feat")).ok())
        .collect();
    let first = text(c.get("FirstName"));
    let last = text(c.get("LastName"));
    StoryCharacter {
        name: if last.is_empty() { first } else { format!("{first} {last}") },
        appearance: u16::try_from(int(c, "Appearance_Type")).unwrap_or(0),
        gender: byte("Gender"),
        portrait: u16::try_from(int(c, "PortraitId")).unwrap_or(0),
        level: classes.iter().map(|&(_, levels)| levels).sum(),
        classes,
        abilities: [byte("Str"), byte("Dex"), byte("Con"), byte("Int"), byte("Wis"), byte("Cha")],
        skills,
        feats,
        powers,
        hp: shown(c, "CurrentHitPoints", "HitPoints", "MaxHitPoints").max(1) * 100,
        fp: shown(c, "CurrentForce", "ForcePoints", "MaxForcePoints") * 100,
        max_hp: u16::try_from(int(c, "MaxHitPoints").max(1)).unwrap_or(1),
        max_fp: u16::try_from(int(c, "MaxForcePoints").max(int(c, "ForcePoints")).max(0)).unwrap_or(0),
        alignment: byte("GoodEvil"),
        xp: i32::try_from(int(c, "Experience")).unwrap_or(0),
        ..StoryCharacter::default()
    }
}

/// The story of the original save in `folder`, and lines about what it read.
/// What the story has no place for: solo mode, and the skill points each
/// character left unspent (the player's under `None`).
#[derive(Default)]
struct Extras {
    solo: bool,
    /// When the original was saved (Unix seconds).
    saved: u64,
    unspent: Vec<(Option<u8>, u8)>,
}

fn story(folder: &Path, upgrades: &Upgrades, game: &str) -> Result<(Story, String, Vec<String>, Extras), String> {
    let mut extras = Extras::default();
    let mut notes = Vec::new();
    let nfo = gff(&read(&folder.join("savenfo.res"))?, "savenfo.res")?;
    // a FILETIME: 100 ns steps since 1601
    extras.saved = u64::try_from(int(&nfo, "TIMESTAMP") / 10_000_000 - 11_644_473_600).unwrap_or(0);
    let module = text(nfo.get("LASTMODULE")).to_ascii_lowercase();
    if module.is_empty() {
        return Err("savenfo.res names no module".to_string());
    }
    let name = match text(nfo.get("SAVEGAMENAME")) {
        name if name.is_empty() => "Autosave".to_string(),
        name => name,
    };
    let area = text(nfo.get("AREANAME"));
    let globals_gff = gff(&read(&folder.join("GLOBALVARS.res"))?, "GLOBALVARS.res")?;
    let table = gff(&read(&folder.join("PARTYTABLE.res"))?, "PARTYTABLE.res")?;
    let archive = read(&folder.join("SAVEGAME.sav"))?;
    let resources = entries(&archive, "SAVEGAME.sav")?;
    let find = |name: &str, kind: ResType| {
        resources
            .iter()
            .find(|(resref, restype, _)| resref == name && *restype == kind)
            .map(|(_, _, data)| data.as_slice())
    };

    let mut story = Story {
        schema: saves::STORY_SCHEMA,
        game: game.to_string(),
        ..Story::default()
    };

    // The player as Module.ifo keeps it (the archive's `pc` is older).
    story.place.module = module.clone();
    let mut current: Option<GffStruct> = None;
    if let Some(module_archive) = find(&module, ResType::SAV) {
        let inner = entries(module_archive, &module)?;
        if let Some((_, _, ifo)) = inner.iter().find(|(_, kind, _)| *kind == ResType::IFO) {
            let ifo = gff(ifo, "Module.ifo")?;
            if let Some(player) = ifo.list("Mod_PlayerList").first() {
                let at = |label: &str| player.float(label).unwrap_or(0.0);
                story.place.position = [at("XPosition"), at("YPosition"), at("ZPosition")];
                story.place.facing = at("YOrientation").atan2(at("XOrientation")).to_degrees();
                current = Some(player.clone());
            }
        }
    } else {
        notes.push(format!("{module}: the save has no archive of it; the player arrives at its entry"));
    }

    let (numbers, booleans, strings) = globals(&globals_gff);
    notes.push(format!(
        "globals: {} numbers, {} booleans, {} strings",
        numbers.len(),
        booleans.len(),
        strings.len()
    ));
    story.globals.numbers = numbers;
    story.globals.booleans = booleans;
    story.globals.strings = strings;

    let pc = match current {
        Some(player) => player,
        None => gff(find("pc", ResType::UTC).ok_or("SAVEGAME.sav has no pc")?, "pc")?,
    };
    let mut player = character(&pc);
    player.seat = Some(0);
    player.leader = true;
    story.items.insert("player0".to_string(), worn(&pc, upgrades));
    notes.push(format!(
        "{}: level {} ({:?}), {} feats, {} powers, {} items worn",
        player.name,
        player.level,
        player.classes,
        player.feats.len(),
        player.powers.len(),
        story.items["player0"].len()
    ));
    extras.unspent.push((None, points(&pc)));
    story.party.push(player);
    story.leader = "player0".to_string();

    let members: Vec<u8> = table
        .list("PT_MEMBERS")
        .iter()
        .filter_map(|member| u8::try_from(int(member, "PT_MEMBER_ID")).ok())
        .collect();
    let influence: Vec<i64> = table.list("PT_INFLUENCE").iter().map(|entry| int(entry, "PT_NPC_INFLUENCE")).collect();
    // only those joined: a slot can hold a stand-in before that
    let available: Vec<bool> = table
        .list("PT_AVAIL_NPCS")
        .iter()
        .map(|entry| int(entry, "PT_NPC_AVAIL") != 0)
        .collect();
    let companions = if game == "k1" { COMPANIONS_K1 } else { COMPANIONS };
    let solo = int(&table, "PT_SOLOMODE") != 0;
    for &(number, template) in companions {
        if !available.get(usize::from(number)).copied().unwrap_or(false) {
            continue;
        }
        let Some(bytes) = find(&format!("availnpc{number}"), ResType::UTC) else {
            continue;
        };
        let creature = gff(bytes, template)?;
        let mut companion = character(&creature);
        companion.npc = Some(number);
        companion.template = template.to_string();
        companion.member = members.contains(&number);
        if companion.member {
            let at = |label: &str| creature.float(label).unwrap_or(0.0);
            let position = [at("XPosition"), at("YPosition"), at("ZPosition")];
            // Out of solo mode companions follow the leader, so a place far
            // from the player is one from before the area changed (an
            // autosave's); such a companion arrives beside the player. In solo
            // mode each stays where it was left, however far.
            let player = story.place.position;
            let across = (position[0] - player[0]).hypot(position[1] - player[1]);
            let near = solo || across <= 10.0 && (position[2] - player[2]).abs() <= 3.0;
            if position != [0.0; 3] && near {
                let facing = at("YOrientation").atan2(at("XOrientation")).to_degrees();
                companion.place = Some((position, facing));
            }
        }
        companion.influence = influence
            .get(usize::from(number))
            .map(|&value| u8::try_from(value.clamp(0, 100)).unwrap_or(50));
        story
            .items
            .insert(format!("npc{number}"), worn(&creature, upgrades));
        notes.push(format!(
            "companion {} ({template}): level {}{}, influence {:?}",
            companion.name,
            companion.level,
            if companion.member { ", in the party" } else { "" },
            companion.influence
        ));
        extras.unspent.push((Some(number), points(&creature)));
        story.party.push(companion);
    }

    let inventory = gff(find("inventory", ResType::RES).ok_or("SAVEGAME.sav has no inventory")?, "inventory")?;
    let carried: Vec<StoryItem> = inventory
        .list("ItemList")
        .iter()
        .filter_map(|s| item(s, None, upgrades))
        .collect();
    notes.push(format!("inventory: {} items", carried.len()));
    story.items.insert("party".to_string(), carried);

    story.gold = i32::try_from(int(&table, "PT_GOLD")).unwrap_or(0);
    story.components = i32::try_from(int(&table, "PT_ITEM_COMPONEN")).unwrap_or(0);
    story.chemicals = i32::try_from(int(&table, "PT_ITEM_CHEMICAL")).unwrap_or(0);
    story.journal = table
        .list("JNL_Entries")
        .iter()
        .map(|entry| (text(entry.get("JNL_PlotID")).to_ascii_lowercase(), i32::try_from(int(entry, "JNL_State")).unwrap_or(0)))
        .filter(|(quest, _)| !quest.is_empty())
        .collect();
    notes.push(format!("journal: {} quests, gold {}", story.journal.len(), story.gold));
    if let Some(map) = table.child("GlxyMap") {
        let mask = |label: &str| -> Vec<u8> {
            let bits = int(map, label);
            (0..32u8).filter(|bit| bits & (1 << bit) != 0).collect()
        };
        story.galaxy.available = mask("GlxyMapPlntMsk");
        story.galaxy.selectable = mask("GlxyMapSelectable");
        story.galaxy.selected = u8::try_from(int(map, "GlxyMapSelPnt")).ok();
    }

    // every module saved has run its spawn scripts
    for (resref, kind, _) in &resources {
        if *kind == ResType::SAV {
            story.visited.insert(
                resref.clone(),
                StoryModule {
                    spawns_ran: true,
                    ..StoryModule::default()
                },
            );
        }
    }
    notes.push(format!(
        "{} visited modules",
        story.visited.len()
    ));
    extras.solo = int(&table, "PT_SOLOMODE") != 0;
    Ok((story, format!("{name} ({area})"), notes, extras))
}

/// An object of a saved module's GIT.
struct SavedObject {
    tag: String,
    at: [f32; 3],
    dead: bool,
    open: u8,
    locked: bool,
    /// Its locals (`SWVarTable`).
    flags: Vec<(u32, bool)>,
    numbers: Vec<(u32, i32)>,
    taken: bool,
    /// What a container holds (`HasInventory`); none for the rest.
    contents: Option<Vec<StoryItem>>,
}

/// The objects of one kind in a saved module's GIT (`list`).
fn saved_objects(git: &GffStruct, list: &str, position: [&str; 3], upgrades: &Upgrades) -> Vec<SavedObject> {
    git.list(list)
        .iter()
        .map(|s| {
            let at = |label: &str| s.float(label).unwrap_or(0.0);
            let mut flags = Vec::new();
            let mut numbers = Vec::new();
            if let Some(table) = s.child("SWVarTable") {
                for (word, entry) in table.list("BitArray").iter().enumerate() {
                    let bits = int(entry, "Variable") as u32;
                    for bit in 0..32u32 {
                        if bits & (1 << bit) != 0 {
                            flags.push((word as u32 * 32 + bit, true));
                        }
                    }
                }
                for (index, entry) in table.list("ByteArray").iter().enumerate() {
                    let value = int(entry, "Variable");
                    if value != 0 {
                        numbers.push((index as u32, i32::try_from(value).unwrap_or(0)));
                    }
                }
            }
            SavedObject {
                tag: text(s.get("Tag")).to_ascii_lowercase(),
                at: [at(position[0]), at(position[1]), at(position[2])],
                dead: s.get("CurrentHitPoints").is_some() && int(s, "CurrentHitPoints") <= 0,
                open: u8::try_from(int(s, "OpenState").clamp(0, 2)).unwrap_or(0),
                locked: int(s, "Locked") != 0,
                flags,
                numbers,
                taken: false,
                contents: (int(s, "HasInventory") != 0)
                    .then(|| s.list("ItemList").iter().filter_map(|i| item(i, None, upgrades)).collect()),
            }
        })
        .collect()
}

/// What a visited module kept: each placement is matched by tag, nearest
/// first, among the saved objects of its kind; one not found, or dead, is
/// destroyed.
fn visited_module(
    placed: &[std::sync::Arc<sim::module::ObjectData>],
    git: &GffStruct,
    upgrades: &Upgrades,
) -> StoryModule {
    use saves::story::{OriginKey, StoryPlacement};
    use sim::module::ObjectKind;
    let mut creatures = saved_objects(git, "Creature List", ["XPosition", "YPosition", "ZPosition"], upgrades);
    let mut doors = saved_objects(git, "Door List", ["X", "Y", "Z"], upgrades);
    let mut placeables = saved_objects(git, "Placeable List", ["X", "Y", "Z"], upgrades);
    let mut kept = StoryModule {
        spawns_ran: true,
        ..StoryModule::default()
    };
    for (index, object) in placed.iter().enumerate() {
        kept.roster.push(StoryPlacement {
            kind: object.kind.name().to_string(),
            template: object.template.clone(),
            tag: object.tag.clone(),
        });
        let saved = match object.kind {
            ObjectKind::Creature => &mut creatures,
            ObjectKind::Door => &mut doors,
            ObjectKind::Placeable => &mut placeables,
            _ => continue,
        };
        let key = OriginKey {
            index: index as u32,
            template: object.template.clone(),
            kind: object.kind.name().to_string(),
            tag: object.tag.clone(),
        };
        let distance = |at: [f32; 3]| {
            let d = [at[0] - object.position[0], at[1] - object.position[1], at[2] - object.position[2]];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        let found = saved
            .iter_mut()
            .filter(|candidate| !candidate.taken && candidate.tag == object.tag)
            .min_by(|a, b| distance(a.at).total_cmp(&distance(b.at)));
        let Some(found) = found else {
            kept.destroyed.push(key);
            continue;
        };
        found.taken = true;
        if found.dead {
            kept.destroyed.push(key);
            continue;
        }
        if object.kind == ObjectKind::Door {
            let lock = if found.locked {
                sim::lock::LOCKED
            } else {
                sim::lock::UNLOCKED
            };
            kept.doors.push((key.clone(), found.open, lock));
        } else if object.kind == ObjectKind::Placeable && !found.locked {
            kept.doors.push((key.clone(), 0, sim::lock::UNLOCKED));
        }
        for &(index, on) in &found.flags {
            kept.locals.push((key.clone(), 0, index, i32::from(on)));
        }
        for &(index, value) in &found.numbers {
            kept.locals.push((key.clone(), 1, index, value));
        }
        if let Some(items) = found.contents.take() {
            kept.contents.push((key.clone(), items));
        }
    }
    kept
}

/// The item templates of the install and of `modules`' own archives, by
/// their tag: what names an item whose tag is not its template's name.
fn templates_by_tag(installer: &Installer, modules: &[String]) -> BTreeMap<String, String> {
    let mut by_tag = BTreeMap::new();
    for module in modules {
        let Ok(resolver) = installer.resolver(module) else {
            continue;
        };
        for name in resolver.names(ResType::UTI) {
            if by_tag.values().any(|known| known == &name) {
                continue;
            }
            let Some(uti) = resolver.read(&name, ResType::UTI).and_then(|bytes| Gff::parse(&bytes).ok()) else {
                continue;
            };
            let tag = text(uti.root.get("Tag")).to_ascii_lowercase();
            if !tag.is_empty() {
                by_tag.entry(tag).or_insert(name);
            }
        }
    }
    by_tag
}

/// Imports the original save in `folder` as a kjk save in `root` (kjk's
/// saves folder when none), under the next free number. The save is KOTOR's
/// when it is in KOTOR's folder, else KOTOR II's.
pub fn import(discovery: &vfs::Discovery, folder: &Path, root: Option<&Path>) -> Result<Imported, String> {
    import_with(&installer(discovery, game_of(discovery, folder))?, folder, root, None)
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

/// The same with `installer`, written as save `slot` when one is named.
pub fn import_with(installer: &Installer, folder: &Path, root: Option<&Path>, slot: Option<&str>) -> Result<Imported, String> {
    let nfo = gff(&read(&folder.join("savenfo.res"))?, "savenfo.res")?;
    let resolver = installer.resolver(&text(nfo.get("LASTMODULE")).to_ascii_lowercase())?;
    let upgrades = Upgrades(resolver.read("upgrade", ResType::TWO_DA).and_then(|bytes| TwoDa::parse(&bytes).ok()));
    let game = match installer.game {
        vfs::Game::Kotor1 => "k1",
        _ => "tsl",
    };
    let (mut story, title, mut notes, extras) = story(folder, &upgrades, game)?;
    let saved = extras.saved;
    let archive = read(&folder.join("SAVEGAME.sav"))?;
    for (module, kind, data) in entries(&archive, "SAVEGAME.sav")? {
        if kind != ResType::SAV {
            continue;
        }
        let inner = entries(&data, &module)?;
        let Some((_, _, git)) = inner.iter().find(|(_, kind, _)| *kind == ResType::GIT) else {
            continue;
        };
        let git = gff(git, &module)?;
        let placed = match installer.prepare_one(&module, None) {
            Ok(prepared) => prepared.plan.level.placed().clone(),
            Err(error) => {
                notes.push(format!("{module}: not planned ({error}); kept as visited only"));
                continue;
            }
        };
        let kept = visited_module(&placed, &git, &upgrades);
        let open = kept.doors.iter().filter(|(_, state, _)| *state != 0).count();
        notes.push(format!(
            "{module}: {} placements, {} gone or dead, {} doors open, {} story flags, {} containers",
            kept.roster.len(),
            kept.destroyed.len(),
            open,
            kept.locals.len(),
            kept.contents.len()
        ));
        story.visited.insert(module, kept);
    }
    let level = installer.prepare_one(&story.place.module, None)?.plan.level;
    let search = ItemSearch::new(&installer);
    let items = |template: &str| search.facts(template);
    // every item the story holds: the party's and the containers'
    fn all(story: &mut Story) -> impl Iterator<Item = &mut StoryItem> {
        let held = story.visited.values_mut().flat_map(|kept| kept.contents.iter_mut().flat_map(|(_, items)| items));
        story.items.values_mut().flatten().chain(held)
    }
    let mut known: BTreeMap<String, bool> = BTreeMap::new();
    let mut is_known = |template: &str| *known.entry(template.to_string()).or_insert_with(|| items(template).is_some());
    if all(&mut story).any(|item| !is_known(&item.template)) {
        let visited: Vec<String> = story.visited.keys().cloned().collect();
        let mut renamed = 0;
        // the visited modules first, then every module
        for modules in [visited, installer.modules()] {
            if !all(&mut story).any(|item| !is_known(&item.template)) {
                break;
            }
            let by_tag = templates_by_tag(&installer, &modules);
            for item in all(&mut story) {
                if !is_known(&item.template) {
                    if let Some(template) = by_tag.get(&item.template) {
                        item.template = template.clone();
                        renamed += 1;
                    }
                }
            }
        }
        notes.push(format!("items found by tag: {renamed}"));
    }
    // the party's and its members' items, as the story holds them
    let held: Vec<String> = story.items.values().flatten().map(|item| item.template.to_ascii_lowercase()).collect();
    let (mut world, lost) = story.restore(&level, 1, &items)?;
    let player = world
        .snapshot()
        .entities
        .iter()
        .find(|entity| entity.kind == sim::Kind::Avatar(sim::Seat(0)))
        .map(|entity| entity.id.0);
    let mut state = world.script_state().clone();
    state.party.solo = extras.solo;
    // What the party carries was read in the original game: no datapad of
    // it gets a notice. Every template counts, since not every one is known
    // here as a datapad; for the others the mark does nothing.
    state.seen_templates.extend(held);
    for (npc, points) in extras.unspent {
        let holder = match npc {
            None => player,
            Some(number) => state
                .party
                .available
                .get(&number)
                .and_then(|npc| npc.object.or_else(|| npc.kept.as_ref().map(|kept| kept.from))),
        };
        if let (Some(holder), true) = (holder, points > 0) {
            state.unspent.insert(holder, points);
        }
    }
    world.set_script_state(state);
    let save = Save {
        hz: sim::TICK_HZ,
        level: level.id(),
        snapshot: {
            // the world as the first frame shows it knows them too
            let mut snapshot = world.snapshot();
            std::sync::Arc::make_mut(&mut snapshot.goods).seen_templates = world.script_state().seen_templates.clone();
            snapshot
        },
        script: world.script_state().clone(),
        stances: world.stance_ids(),
        power_labels: world.power_labels(),
        feat_labels: world.feat_labels(),
        mods: world.saved_mods(),
    };
    let written = Story::of(&save, &level);
    let meta = Meta {
        name: format!("Imported: {title}"),
        module: story.place.module.clone(),
        area: title,
        saved: if saved > 0 { saved } else { saves::now() },
        seats: 1,
        character: None,
        blake3: None,
        build: Some(env!("KJK_GIT_SHA").to_string()),
        version: Some(env!("KJK_VERSION").to_string()),
        game: Some(game.to_string()),
        formats: Some(Formats {
            save: sim::SAVE_FORMAT,
            snapshot: sim::SNAPSHOT_FORMAT,
            story: saves::STORY_SCHEMA,
        }),
        cheats: false,
        mods: Vec::new(),
        bookmarked: false,
        // shown without portraits, as a save from before they were kept
        party: Vec::new(),
        played: u64::try_from(int(&nfo, "TIMEPLAYED")).ok().filter(|seconds| *seconds > 0),
    };
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => saves::folder(|var| std::env::var(var).ok()).ok_or("no saves folder for kjk")?,
    };
    std::fs::create_dir_all(&root).map_err(|error| format!("{}: {error}", root.display()))?;
    let id = saves::write_encoded(&root, slot, &save.encode(), &meta, Some(&written))?;
    notes.extend(lost.into_iter().map(|line| format!("not brought back: {line}")));
    Ok(Imported { id, root, notes })
}

/// The file in the saves folder that remembers each original save imported:
/// its folder's name, when its SAVEGAME.sav was written, and the save made.
const IMPORTED: &str = "imported.json";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Remembered {
    saves: BTreeMap<String, (u64, String)>,
}

/// What `import_all` did: the saves made or made again (original folder,
/// save id), those that failed and why, and how many were up to date.
#[derive(Debug, Default)]
pub struct ImportedAll {
    pub imported: Vec<(String, String)>,
    pub failed: Vec<(String, String)>,
    pub unchanged: usize,
}

/// How far `import_all` is: the saves done and the saves it imports, for
/// the Load screen's button.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: std::sync::atomic::AtomicUsize,
    pub total: std::sync::atomic::AtomicUsize,
}

/// An original save `import_all` imports: its game, its folder, the name it
/// is remembered by, when it was written, and the save it was made into.
struct Pending {
    game: vfs::Game,
    folder: PathBuf,
    name: String,
    written: u64,
    slot: Option<String>,
}

/// Every original save of KOTOR and KOTOR II imported into `root` that is
/// not yet, or was saved again since (with `again`, every one); one imported
/// before is written over its own save. KOTOR II's are remembered by their
/// folder's name, KOTOR's by `k1/` and their folder's name. `progress`
/// counts the saves as they are done.
pub fn import_all(discovery: &vfs::Discovery, root: &Path, again: bool, progress: &Progress) -> Result<ImportedAll, String> {
    use std::sync::atomic::Ordering;
    let games = [(vfs::Game::Kotor1, "k1/"), (vfs::Game::Kotor2, "")];
    if !games.iter().any(|(game, _)| discovery.get(*game).is_some()) {
        return Err("neither KOTOR nor KOTOR II is installed".to_string());
    }
    let list = root.join(IMPORTED);
    let mut remembered: Remembered = std::fs::read_to_string(&list)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut done = ImportedAll::default();
    let mut pending = Vec::new();
    for (game, prefix) in games {
        let Some(install) = discovery.get(game) else {
            continue;
        };
        // a game never saved has no saves folder
        let Ok(read) = std::fs::read_dir(install.root.join("saves")) else {
            continue;
        };
        let mut folders: Vec<PathBuf> = read
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.join("SAVEGAME.sav").is_file())
            .collect();
        folders.sort();
        for folder in folders {
            let name = folder.file_name().map_or_else(String::new, |n| format!("{prefix}{}", n.to_string_lossy()));
            let written = std::fs::metadata(folder.join("SAVEGAME.sav"))
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|when| when.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_secs());
            let before = remembered.saves.get(&name).cloned();
            if let Some((at, id)) = &before
                && *at == written
                && !again
                && root.join(id).is_dir()
            {
                done.unchanged += 1;
                continue;
            }
            let slot = before.map(|(_, id)| id).filter(|id| root.join(id).is_dir());
            pending.push(Pending { game, folder, name, written, slot });
        }
    }
    progress.total.store(pending.len(), Ordering::Relaxed);
    let mut installer: Option<Installer> = None;
    for save in pending {
        if installer.as_ref().is_none_or(|installer| installer.game != save.game) {
            installer = Some(self::installer(discovery, save.game)?);
        }
        let installer = installer.as_ref().expect("made above");
        match import_with(installer, &save.folder, Some(root), save.slot.as_deref()) {
            Ok(imported) => {
                remembered.saves.insert(save.name.clone(), (save.written, imported.id.clone()));
                done.imported.push((save.name, imported.id));
                let text = serde_json::to_string_pretty(&remembered).map_err(|error| error.to_string())?;
                std::fs::write(&list, text).map_err(|error| format!("{}: {error}", list.display()))?;
            }
            Err(why) => done.failed.push((save.name, why)),
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(done)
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
