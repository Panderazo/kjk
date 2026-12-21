//! Original KOTOR and KOTOR II saves imported into kjk's saves folder, from
//! the Solo screen's row and `kjk import-original`. Each save goes through
//! `save_import`, as the save editor's import does: read, translated, built
//! and checked. On top of that this keeps, for a player who imports in the
//! game:
//!
//! - every original save of both games imported at once (`import_all`),
//!   each one written over its own earlier import when it was saved again
//!   (`imported.json` in the saves folder remembers them);
//! - the original save's date, not the import's;
//! - no notice for a datapad the party already carried;
//! - each companion's own XP, as the original game kept it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use save_import::Install;
use save_import::build::{Built, Editor};
use vfs::Game;

/// What `import` wrote: the save's id, the folder it is in, and the
/// import's report.
#[derive(Debug)]
pub struct Imported {
    pub id: String,
    pub root: PathBuf,
    pub notes: Vec<String>,
}

/// How far `import_all` is: the saves done and the saves it imports, for
/// the Solo screen's row.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
}

/// What `import_all` did: the saves made or made again (original folder,
/// save id), those that failed and why, and how many were up to date.
#[derive(Debug, Default)]
pub struct ImportedAll {
    pub imported: Vec<(String, String)>,
    pub failed: Vec<(String, String)>,
    pub unchanged: usize,
}

/// The file in the saves folder that remembers each original save imported:
/// its folder's name, when its SAVEGAME.sav was written, and the save made.
const IMPORTED: &str = "imported.json";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Remembered {
    saves: BTreeMap<String, (u64, String)>,
}

/// The installs a run of imports opened, each once.
#[derive(Default)]
struct Installs(BTreeMap<Game, Arc<Install>>);

impl Installs {
    fn of(&mut self, discovery: &vfs::Discovery, game: Game) -> Result<Arc<Install>, String> {
        if let Some(install) = self.0.get(&game) {
            return Ok(install.clone());
        }
        let install = Arc::new(Install::open(discovery, game)?);
        self.0.insert(game, install.clone());
        Ok(install)
    }
}

/// The original save in `folder` imported as a new kjk save in `root`
/// (kjk's saves folder when none).
pub fn import(discovery: &vfs::Discovery, folder: &Path, root: Option<&Path>) -> Result<Imported, String> {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => crate::save_view::folder().ok_or("no saves folder for kjk")?,
    };
    std::fs::create_dir_all(&root).map_err(|error| format!("{}: {error}", root.display()))?;
    let (id, report) = import_one(discovery, &mut Installs::default(), folder, &root, None)?;
    Ok(Imported {
        id,
        root,
        notes: report.lines().map(str::to_string).collect(),
    })
}

/// The save in `folder` imported into `root`, as save `slot` when one is
/// named; the save's id and the import's report.
fn import_one(
    discovery: &vfs::Discovery,
    installs: &mut Installs,
    folder: &Path,
    root: &Path,
    slot: Option<&str>,
) -> Result<(String, String), String> {
    let vanilla = fmt_odyssey::save::read_path(folder).map_err(|error| error.to_string())?;
    let game = save_import::game_of(&vanilla).map_err(|refusal| refusal.to_string())?;
    let install = installs.of(discovery, game)?;
    let translation = save_import::translate(&vanilla, &install);
    if let Some(refusal) = &translation.report.refusal {
        return Err(refusal.to_string());
    }
    let portraits = edit::InstallSource::open(discovery, game)
        .ok()
        .and_then(|source| session::portraits::Portraits::read(&source));
    let stamp = crate::build_stamp();
    let editor = Editor {
        build: Some(stamp.git_sha.into()),
        version: stamp.version.into(),
    };
    let mut built = save_import::build::plan(discovery, game, &translation.story)
        .and_then(|level| {
            save_import::build::build(&vanilla, &translation, &install, &level, portraits.as_ref(), &editor)
        })
        .map_err(|failure| failure.to_string())?;
    carried_seen(&mut built);
    companions_xp(&mut built, &translation.story);
    if let Some(seconds) = translation.header.timestamp.and_then(unix_seconds) {
        built.meta.saved = seconds;
    }
    let id = saves::write_encoded(root, slot, &built.save.encode(), &built.meta, Some(&built.story))?;
    if let Some(shot) = &built.shot {
        let path = root.join(&id).join(ui::assets::SHOT_FILE);
        std::fs::write(&path, shot).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok((id, format!("{}\n{}", translation.report, built.text())))
}

/// What the party carries known as seen, in the save's script state and in
/// its first snapshot, which the screens read before the first step: the
/// original game showed these datapads already, so none gets a notice.
fn carried_seen(built: &mut Built) {
    let carried: Vec<String> = (built.story.items.values().flatten())
        .map(|item| item.template.to_ascii_lowercase())
        .collect();
    built.save.script.seen_templates.extend(carried);
    Arc::make_mut(&mut built.save.snapshot.goods).seen_templates = built.save.script.seen_templates.clone();
}

/// Each companion's own XP from `story` (the translated one, as the
/// original game kept it), where the build gave every companion the
/// party's: a companion holding XP of its own levels by it
/// (`sim::script::xp`).
fn companions_xp(built: &mut Built, story: &saves::Story) {
    let script = &mut built.save.script;
    for companion in &story.party {
        let Some(npc) = (companion.npc).and_then(|number| script.party.available.get(&number)) else {
            continue;
        };
        if let Some(holder) = npc.object.or_else(|| npc.kept.as_ref().map(|kept| kept.from)) {
            script.xp.insert(holder, companion.xp);
        }
    }
}

/// A FILETIME (100 ns steps from 1601, as the original games keep
/// `TIMESTAMP`) in Unix seconds.
fn unix_seconds(filetime: i64) -> Option<u64> {
    u64::try_from(filetime / 10_000_000 - 11_644_473_600).ok().filter(|seconds| *seconds > 0)
}

/// Every original save of KOTOR and KOTOR II imported into `root` that is
/// not yet, or was saved again since (with `again`, every one); one imported
/// before is written over its own save. KOTOR II's are remembered by their
/// folder's name, KOTOR's by `k1/` and their folder's name. `progress`
/// counts the saves as they are done.
pub fn import_all(discovery: &vfs::Discovery, root: &Path, again: bool, progress: &Progress) -> Result<ImportedAll, String> {
    let games = [(Game::Kotor1, "k1/"), (Game::Kotor2, "")];
    if !games.iter().any(|(game, _)| discovery.get(*game).is_some()) {
        return Err("neither KOTOR nor KOTOR II is installed".to_string());
    }
    std::fs::create_dir_all(root).map_err(|error| format!("{}: {error}", root.display()))?;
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
            pending.push((folder, name, written, slot));
        }
    }
    progress.total.store(pending.len(), Ordering::Relaxed);
    let mut installs = Installs::default();
    for (folder, name, written, slot) in pending {
        match import_one(discovery, &mut installs, &folder, root, slot.as_deref()) {
            Ok((id, _)) => {
                remembered.saves.insert(name.clone(), (written, id.clone()));
                done.imported.push((name, id));
                let text = serde_json::to_string_pretty(&remembered).map_err(|error| error.to_string())?;
                std::fs::write(&list, text).map_err(|error| format!("{}: {error}", list.display()))?;
            }
            Err(why) => done.failed.push((name, why)),
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(done)
}
