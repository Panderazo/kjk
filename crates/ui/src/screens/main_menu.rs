//! The main menu, KOTOR 2's (`mainmenu8x6_p`; KOTOR 1's `mainmenu16x12`
//! without the skin), with KOTOR 1's logos in a KOTOR 1 campaign and its
//! own in a KOTOR 2 one. Our entries take its buttons by place, top to
//! bottom, whatever the layout named them for (new game, load, movies,
//! music, options, exit): Solo, Host, Join, Options, then when both games
//! are installed the other campaign's name (`The Sith Lords` / `KOTOR`) to
//! switch to it and Exit on the sixth; with one game installed, Exit on
//! the fifth and the sixth hidden. Every other button and list (more games,
//! a mod's, the developers' warp, the module list) is hidden; the
//! downloadable-content notice shows the build. A layout without that
//! notice (KOTOR 2's before Aspyr's update, which widescreen mods start
//! from) gets Aspyr's. Back does nothing here. Up on the top button moves
//! the focus to the bottom one, and Down on the bottom button to the top
//! one (`Screen::focus_wraps`).

use fmt_odyssey::gui::{Control, Gui, Kind, Rect, Text};

use crate::intent::Intent;
use crate::paint::ControlState;
use crate::screen::{Screen, ScreenId};
use crate::screens::tab::{hidden, image};
use crate::skin::CAMPAIGN_LOGO;
use crate::strings;
use crate::vm::{SceneView, ViewModel};

pub struct MainMenu {
    /// The parts of the backing's picture its two pieces draw, when
    /// KOTOR 1's own layout gets a sixth band (`shape`).
    backing: std::sync::Mutex<Option<[[f32; 2]; 2]>>,
}

impl MainMenu {
    pub fn new() -> MainMenu {
        MainMenu {
            backing: std::sync::Mutex::new(None),
        }
    }
}

/// KOTOR 1's backing of the buttons, and its lower piece (`MainMenu::shape`).
const BACKING: &str = "LBL_MENUBG";
const BACKING_LOWER: &str = "LBL_MENUBG_LOWER";

/// The seats a hosted game has unless told otherwise: KOTOR's party (I30
/// P1), the host and two guests.
pub const SEATS: u8 = 3;

/// The first four buttons, always the same: Solo, Host, Join, Options.
const TOP: [(&str, &str, &str); 4] = [
    ("BTN_NEWGAME", strings::SOLO, "solo"),
    ("BTN_LOADGAME", strings::HOST, "host"),
    ("BTN_MOVIES", strings::JOIN, "join"),
    ("BTN_MUSIC", strings::OPTIONS, "options"),
];

/// The fifth and sixth buttons: Exit on the fifth when one game is
/// installed, or the campaign switch on the fifth and Exit on the sixth
/// when both are.
const FIFTH: &str = "BTN_OPTIONS";
const SIXTH: &str = "BTN_EXIT";

/// The downloadable-content notice's label, which shows the build instead.
const NEW_CONTENT: &str = "LBL_NEWCONTENT";

/// Whether both KOTOR games are installed, so the switch button is shown.
fn can_switch(vm: &ViewModel) -> bool {
    vm.campaigns.len() > 1
}

/// The campaign the switch button moves the menu to.
fn other_campaign(vm: &ViewModel) -> vfs::Game {
    match vm.session.campaign {
        Some(vfs::Game::Kotor2) => vfs::Game::Kotor1,
        _ => vfs::Game::Kotor2,
    }
}

/// Aspyr's downloadable-content notice (`mainmenu8x6_p`): its place, its
/// alignment (centred across, at the bottom) and its colour.
fn new_content() -> Control {
    Control {
        kind: Kind::Label,
        tag: NEW_CONTENT.into(),
        parent: -1,
        extent: Rect {
            left: 50,
            top: 439,
            width: 247,
            height: 86,
        },
        text: Some(Text {
            font: "dialogfont16x16".into(),
            alignment: 34,
            color: Some([0.101_960_786, 0.698_039_23, 0.549_019_63]),
            ..Text::default()
        }),
        ..Control::default()
    }
}

/// A button or list of the layout that none of ours is on.
fn unbound(tag: &str, switch: bool) -> bool {
    (tag.starts_with("BTN_") || tag.starts_with("LB_"))
        && !TOP.iter().any(|(button, ..)| *button == tag)
        && tag != FIFTH
        && !(switch && tag == SIXTH)
}

impl Screen for MainMenu {
    fn id(&self) -> ScreenId {
        ScreenId("main_menu")
    }

    fn layout(&self) -> &str {
        "mainmenu16x12"
    }

    fn state(&self, control: &Control, vm: &ViewModel) -> ControlState {
        let tag = control.tag.as_str();
        if let Some((_, words, _)) = TOP.iter().find(|(button, ..)| *button == tag) {
            return ControlState {
                text: Some(strings::bytes(words)),
                ..ControlState::default()
            };
        }
        let switch = can_switch(vm);
        if tag == FIFTH {
            let words = if switch {
                match other_campaign(vm) {
                    vfs::Game::Kotor2 => strings::KOTOR_2,
                    _ => strings::KOTOR_1,
                }
            } else {
                strings::EXIT
            };
            return ControlState {
                text: Some(strings::bytes(words)),
                ..ControlState::default()
            };
        }
        if switch && tag == SIXTH {
            return ControlState {
                text: Some(strings::bytes(strings::EXIT)),
                ..ControlState::default()
            };
        }
        let backing = self.backing.lock().ok().and_then(|rows| *rows);
        if let (Some([upper, lower]), BACKING | BACKING_LOWER) = (backing, tag) {
            return ControlState {
                fill_uv: Some({
                    let [top, bottom] = if tag == BACKING { upper } else { lower };
                    [0.0, top, 1.0, bottom]
                }),
                ..ControlState::default()
            };
        }
        let kotor2 = vm.session.campaign == Some(vfs::Game::Kotor2);
        match tag {
            "LBL_BW" | "LBL_LUCAS" => hidden(),
            // KOTOR 2's own logo on its campaign's menu.
            "LBL_GAMELOGO" if kotor2 => ControlState::default(),
            "LBL_GAMELOGO" => image(Some(CAMPAIGN_LOGO.into())),
            // The campaign's menu model behind the menu, over the layout's
            // backdrop (`gui_scene`).
            "LBL_3DVIEW" => ControlState {
                scene: Some(SceneView::MainMenu),
                wide: true,
                ..ControlState::default()
            },
            NEW_CONTENT => ControlState {
                text: Some(strings::bytes(&vm.session.version)),
                ..ControlState::default()
            },
            tag if unbound(tag, switch) => hidden(),
            _ => ControlState::default(),
        }
    }

    fn press(&mut self, tag: &str, vm: &ViewModel, out: &mut Vec<Intent>) {
        if let Some((.., opens)) = TOP.iter().find(|(button, ..)| *button == tag) {
            out.push(Intent::Open(opens));
            return;
        }
        let switch = can_switch(vm);
        if tag == FIFTH {
            if switch {
                out.push(Intent::Campaign(other_campaign(vm)));
            } else {
                out.push(Intent::Quit);
            }
        } else if switch && tag == SIXTH {
            out.push(Intent::Quit);
        }
    }

    fn back(&mut self, _: &mut Vec<Intent>) {}

    /// Aspyr's notice where the layout has none, so the build shows.
    fn shape(&self, gui: &mut Gui) {
        if gui.find(NEW_CONTENT).is_none() {
            gui.controls.push(new_content());
        }
        // KOTOR 1's own layout has five buttons and no Music: its fourth is
        // Options and its fifth Exit. A sixth goes one step under the
        // fifth, for Exit when the fifth switches the campaign.
        if gui.find("BTN_MUSIC").is_none() {
            for control in &mut gui.controls {
                control.tag = match control.tag.as_str() {
                    "BTN_OPTIONS" => "BTN_MUSIC".into(),
                    "BTN_EXIT" => FIFTH.into(),
                    _ => continue,
                };
            }
            let third = gui
                .find("BTN_MOVIES")
                .map(|button| button.extent.top + button.extent.height);
            let fourth = gui.find("BTN_MUSIC").map(|button| button.extent.top);
            let (Some(third), Some(fourth), Some(fifth)) = (third, fourth, gui.find(FIFTH)) else {
                return;
            };
            let pitch = fifth.extent.top - fourth;
            // The buttons' backing, a picture of five bands, gets a sixth: it
            // is cut between the third band and the fourth, and its lower
            // piece starts a band earlier. Its bands from the fourth on are
            // then a band lower, the last one under the fifth button.
            let cut = (third + fourth) / 2;
            let Some(mut sixth) = gui.find(FIFTH).cloned() else {
                return;
            };
            sixth.tag = SIXTH.into();
            sixth.id = crate::screens::next_id(gui);
            sixth.extent.top += pitch;
            gui.controls.push(sixth);
            let Some(at) = gui
                .controls
                .iter()
                .position(|control| control.tag == BACKING)
            else {
                return;
            };
            let whole = gui.controls[at].extent;
            let tall = whole.height as f32;
            let above = (cut - whole.top) as f32;
            let mut lower = gui.controls[at].clone();
            gui.controls[at].extent.height = cut - whole.top;
            lower.tag = BACKING_LOWER.into();
            lower.extent.top = cut;
            lower.extent.height = whole.height - (cut - whole.top) + pitch;
            gui.controls.insert(at + 1, lower);
            if let Ok(mut rows) = self.backing.lock() {
                *rows = Some([[0.0, above / tall], [(above - pitch as f32) / tall, 1.0]]);
            }
        }
    }

    fn first_focus(&self) -> Option<&str> {
        Some("BTN_NEWGAME")
    }

    /// Up on Solo goes to Exit, and Down on Exit goes to Solo.
    fn focus_wraps(&self) -> bool {
        true
    }
}
