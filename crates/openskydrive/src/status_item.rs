//! The menu-bar item: shows that a session is running and what its API use has cost so far,
//! and offers Stop, Quit, a switch for the assistant's cursor, and the choice of the language
//! it speaks, of its voice and, with GPT-Live, of the backend model and its reasoning effort
//! (a slider). When a newer version is known, a line in the menu says so.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSControlStateValue, NSControlStateValueOff, NSControlStateValueOn, NSEventType, NSMenu,
    NSMenuDelegate, NSMenuItem, NSSlider, NSStatusBar, NSStatusItem, NSTextField, NSVariableStatusItemLength,
    NSView, NSWorkspace,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};
use osd_engine::Language;
use osd_engine::gpt_live::{EFFORTS, split_backend};
use osd_engine::language::VOICES;
use std::cell::Cell;
use std::sync::{Arc, OnceLock};

/// Marks the menu line that tells of a newer version, so it can be found again.
const UPDATE_ITEM_TAG: isize = 1;
/// The tag of the first language in the Language submenu; the others follow in the order of
/// [`Language::ALL`].
const FIRST_LANGUAGE_TAG: isize = 100;
/// The tag of the first voice in the Voice submenu; the others follow in the order of
/// [`VOICES`].
const FIRST_VOICE_TAG: isize = 200;
/// The tag of the first backend model in the Backend Model submenu; the others follow in the
/// order of [`Actions::backend_models`].
const FIRST_BACKEND_TAG: isize = 300;
/// Tags of the options of the [`Choice`] submenus: the submenu's position times
/// [`CHOICE_STRIDE`], plus the option's position, past this base.
const FIRST_CHOICE_TAG: isize = 1000;
const CHOICE_STRIDE: isize = 100;

/// A setting chosen from a submenu of options, one of them ticked.
pub struct Choice {
    /// The submenu's name.
    pub title: &'static str,
    /// The options, as value and name.
    pub options: Vec<(&'static str, &'static str)>,
    /// The value chosen now.
    pub current: Box<dyn Fn() -> String>,
    /// Chooses a value.
    pub on_choose: Box<dyn Fn(&str)>,
}

/// Marks the menu line that shows the cost so far.
const COST_ITEM_TAG: isize = 2;
/// Marks the first menu line, which says whether the assistant is listening.
const HEADER_ITEM_TAG: isize = 3;
/// Marks the line that pauses or resumes listening.
const PAUSE_ITEM_TAG: isize = 4;

/// The first line of the menu and the pause line, for a listening or a paused assistant.
fn pause_titles(is_paused: bool) -> (&'static str, &'static str) {
    if is_paused {
        ("OpenSkyDrive is paused", "Resume Listening (Esc Esc)")
    } else {
        ("OpenSkyDrive is listening", "Pause Listening (Esc Esc)")
    }
}

/// The menu line for the cost so far, such as `API cost since start: $0.042`.
pub fn cost_title(summary: &str) -> String {
    format!("API cost since start: {summary}")
}

/// The menu line for a newer version.
pub fn update_title(version: &str) -> String {
    format!("Version {version} is available…")
}

/// What the menu's commands do.
pub struct Actions {
    /// Whether the assistant's cursor is shown; the menu item's tick follows it.
    pub is_cursor_shown: Cell<bool>,
    /// Shows or hides the assistant's cursor.
    pub on_cursor_shown: Box<dyn Fn(bool)>,
    /// The language the assistant speaks; the tick in the Language submenu follows it.
    pub language: Cell<Language>,
    /// Switches the assistant to another language.
    pub on_language: Box<dyn Fn(Language)>,
    /// The voice the assistant speaks with now, in its current language.
    pub current_voice: Box<dyn Fn() -> String>,
    /// Switches the current language to another voice.
    pub on_voice: Box<dyn Fn(&str)>,
    /// Whether GPT-Live sees the screen as live video; `None` without GPT-Live, which leaves
    /// the line out. The menu item's tick follows it.
    pub live_video: Option<Cell<bool>>,
    /// Turns the live video on or off.
    pub on_live_video: Box<dyn Fn(bool)>,
    /// Settings chosen from submenus, under Live Video.
    pub choices: Vec<Choice>,
    /// The backend models to offer, as model and menu name; empty without GPT-Live, which
    /// leaves the submenu out.
    pub backend_models: Vec<(&'static str, &'static str)>,
    /// The backend in use or about to be, as `MODEL:EFFORT`.
    pub current_backend: Box<dyn Fn() -> String>,
    /// Switches to another backend, as `MODEL:EFFORT`.
    pub on_backend: Box<dyn Fn(&str)>,
    /// The cost of the API use so far, for the menu, such as `$0.042`.
    pub cost: Box<dyn Fn() -> String>,
    /// Whether listening is paused.
    pub is_paused: Box<dyn Fn() -> bool>,
    /// Listening: stop what the assistant is saying and doing, and pause listening.
    /// Paused: listen again. The session goes on either way.
    pub on_stop: Box<dyn Fn()>,
    /// End the session and the app.
    pub on_quit: Box<dyn Fn()>,
    /// The newer version, once it is known. Filled in from another thread; the menu reads
    /// it each time it opens.
    pub newer_version: Arc<OnceLock<String>>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements, and this class adds no `Drop`
    // logic beyond dropping its Rust fields. It is created and used on the main thread only.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OpenSkyDriveMenuTarget"]
    #[ivars = Actions]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(stop:))]
        fn stop(&self, _sender: Option<&AnyObject>) {
            (self.ivars().on_stop)();
        }

        #[unsafe(method(toggleCursor:))]
        fn toggle_cursor(&self, sender: Option<&AnyObject>) {
            let actions = self.ivars();
            let is_shown = !actions.is_cursor_shown.get();
            actions.is_cursor_shown.set(is_shown);
            if let Some(item) = sender.and_then(|sender| sender.downcast_ref::<NSMenuItem>()) {
                item.setState(tick(is_shown));
            }
            (actions.on_cursor_shown)(is_shown);
        }

        #[unsafe(method(chooseOption:))]
        fn choose_option(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|sender| sender.downcast_ref::<NSMenuItem>()) else { return };
            let offset = item.tag() - FIRST_CHOICE_TAG;
            let (Ok(which), Ok(option)) = (usize::try_from(offset / CHOICE_STRIDE), usize::try_from(offset % CHOICE_STRIDE))
            else {
                return;
            };
            let Some(choice) = self.ivars().choices.get(which) else { return };
            let Some(&(value, _)) = choice.options.get(option) else { return };
            // SAFETY: as for the language: the submenu outlives its items' actions.
            if let Some(menu) = unsafe { item.menu() } {
                tick_choice(&menu, which, choice, value);
            }
            (choice.on_choose)(value);
        }

        #[unsafe(method(toggleLiveVideo:))]
        fn toggle_live_video(&self, sender: Option<&AnyObject>) {
            let actions = self.ivars();
            let Some(live_video) = &actions.live_video else { return };
            let is_on = !live_video.get();
            live_video.set(is_on);
            if let Some(item) = sender.and_then(|sender| sender.downcast_ref::<NSMenuItem>()) {
                item.setState(tick(is_on));
            }
            (actions.on_live_video)(is_on);
        }

        #[unsafe(method(chooseLanguage:))]
        fn choose_language(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|sender| sender.downcast_ref::<NSMenuItem>()) else { return };
            let Some(language) = language_for_tag(item.tag()) else { return };
            let actions = self.ivars();
            // SAFETY: the item belongs to the Language submenu, which the menu bar item keeps
            // alive while its items can be chosen.
            if let Some(menu) = unsafe { item.menu() } {
                for (index, _) in Language::ALL.iter().enumerate() {
                    if let Some(other) = menu.itemWithTag(language_tag(index)) {
                        other.setState(tick(other.tag() == item.tag()));
                    }
                }
            }
            if actions.language.replace(language) != language {
                (actions.on_language)(language);
            }
        }

        #[unsafe(method(chooseVoice:))]
        fn choose_voice(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|sender| sender.downcast_ref::<NSMenuItem>()) else { return };
            let Some(voice) = voice_for_tag(item.tag()) else { return };
            // SAFETY: as for the language: the Voice submenu outlives its items' actions.
            if let Some(menu) = unsafe { item.menu() } {
                tick_voice(&menu, voice);
            }
            (self.ivars().on_voice)(voice);
        }

        #[unsafe(method(chooseBackend:))]
        fn choose_backend(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|sender| sender.downcast_ref::<NSMenuItem>()) else { return };
            let actions = self.ivars();
            let Some(&(model, _)) = backend_index(item.tag()).and_then(|index| actions.backend_models.get(index))
            else {
                return;
            };
            // The effort stays as set with the slider.
            let current = (actions.current_backend)();
            let choice = format!("{model}:{}", split_backend(&current).1);
            // SAFETY: as for the language: the Backend Model submenu outlives its items' actions.
            if let Some(menu) = unsafe { item.menu() } {
                tick_backend(&menu, &actions.backend_models, &choice);
            }
            (actions.on_backend)(&choice);
        }

        #[unsafe(method(changeEffort:))]
        fn change_effort(&self, sender: Option<&AnyObject>) {
            let Some(slider) = sender.and_then(|sender| sender.downcast_ref::<NSSlider>()) else { return };
            let effort = effort_at(slider.doubleValue());
            // SAFETY: the slider sits in the effort view, built in `install` with its label.
            if let Some(view) = unsafe { slider.superview() } {
                for subview in view.subviews().iter() {
                    if let Some(label) = subview.downcast_ref::<NSTextField>() {
                        label.setStringValue(&NSString::from_str(&effort_title(effort)));
                    }
                }
            }
            // While the slider is dragged only the label follows; the choice is made when it is
            // let go, so a drag across all the steps changes the backend once.
            let mtm = MainThreadMarker::from(self);
            let is_released = NSApplication::sharedApplication(mtm)
                .currentEvent()
                .is_none_or(|event| event.r#type() != NSEventType::LeftMouseDragged);
            if !is_released {
                return;
            }
            let actions = self.ivars();
            let current = (actions.current_backend)();
            let choice = format!("{}:{effort}", split_backend(&current).0);
            if choice != current {
                (actions.on_backend)(&choice);
            }
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            (self.ivars().on_quit)();
        }

        #[unsafe(method(openReleases:))]
        fn open_releases(&self, _sender: Option<&AnyObject>) {
            let page = NSURL::URLWithString(&NSString::from_str(osd_engine::update::RELEASES_PAGE));
            if let Some(page) = page {
                NSWorkspace::sharedWorkspace().openURL(&page);
            }
        }
    }

    unsafe impl NSObjectProtocol for MenuTarget {}

    unsafe impl NSMenuDelegate for MenuTarget {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            let actions = self.ivars();
            // The main menu and the Voice submenu both come here; each finds only its own lines.
            if let Some(item) = menu.itemWithTag(COST_ITEM_TAG) {
                item.setTitle(&NSString::from_str(&cost_title(&(actions.cost)())));
            }
            let (header, pause) = pause_titles((actions.is_paused)());
            if let Some(item) = menu.itemWithTag(HEADER_ITEM_TAG) {
                item.setTitle(&NSString::from_str(header));
            }
            if let Some(item) = menu.itemWithTag(PAUSE_ITEM_TAG) {
                item.setTitle(&NSString::from_str(pause));
            }
            if menu.itemWithTag(voice_tag(0)).is_some() {
                // The language may have changed, and with it the voice.
                tick_voice(menu, &(actions.current_voice)());
            }
            if menu.itemWithTag(FIRST_BACKEND_TAG).is_some() {
                tick_backend(menu, &actions.backend_models, &(actions.current_backend)());
            }
            let Some(version) = actions.newer_version.get() else { return };
            if let Some(item) = menu.itemWithTag(UPDATE_ITEM_TAG) {
                item.setTitle(&NSString::from_str(&update_title(version)));
                item.setHidden(false);
            }
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker, actions: Actions) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(actions);
        // SAFETY: the designated initialiser of the superclass, called once on a freshly
        // allocated object whose fields are set.
        unsafe { msg_send![super(this), init] }
    }
}

/// The installed menu-bar item. It disappears when this is dropped.
pub struct StatusItem {
    item: Retained<NSStatusItem>,
    // Menu items do not retain their target, so it is kept alive here.
    _target: Retained<MenuTarget>,
}

impl Drop for StatusItem {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

/// Puts the item in the menu bar.
pub fn install(mtm: MainThreadMarker, actions: Actions) -> StatusItem {
    let target = MenuTarget::new(mtm, actions);
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        button.setTitle(ns_string!("◉ OSD"));
    }
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let (header_title, pause_title) = pause_titles((target.ivars().is_paused)());
    let header = menu_item(mtm, &NSString::from_str(header_title), None, &target);
    header.setTag(HEADER_ITEM_TAG);
    header.setEnabled(false);
    menu.addItem(&header);
    // Filled in each time the menu opens; see `menu_needs_update`.
    let cost = menu_item(mtm, &NSString::from_str(&cost_title(&(target.ivars().cost)())), None, &target);
    cost.setTag(COST_ITEM_TAG);
    cost.setEnabled(false);
    menu.addItem(&cost);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    let pause = menu_item(mtm, &NSString::from_str(pause_title), Some(sel!(stop:)), &target);
    pause.setTag(PAUSE_ITEM_TAG);
    menu.addItem(&pause);
    let cursor = menu_item(mtm, ns_string!("Show Cursor"), Some(sel!(toggleCursor:)), &target);
    cursor.setState(tick(target.ivars().is_cursor_shown.get()));
    menu.addItem(&cursor);
    let languages = NSMenu::new(mtm);
    languages.setAutoenablesItems(false);
    let current = target.ivars().language.get();
    for (index, language) in Language::ALL.into_iter().enumerate() {
        let title = NSString::from_str(language.name());
        let choice = menu_item(mtm, &title, Some(sel!(chooseLanguage:)), &target);
        choice.setTag(language_tag(index));
        choice.setState(tick(language == current));
        languages.addItem(&choice);
    }
    let language = menu_item(mtm, ns_string!("Language"), None, &target);
    language.setSubmenu(Some(&languages));
    menu.addItem(&language);
    let voices = NSMenu::new(mtm);
    voices.setAutoenablesItems(false);
    for (index, voice) in VOICES.into_iter().enumerate() {
        let title = NSString::from_str(&voice_title(voice));
        let choice = menu_item(mtm, &title, Some(sel!(chooseVoice:)), &target);
        choice.setTag(voice_tag(index));
        voices.addItem(&choice);
    }
    tick_voice(&voices, &(target.ivars().current_voice)());
    // The submenu does not retain its delegate either; `StatusItem` keeps the target alive.
    voices.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    let voice = menu_item(mtm, ns_string!("Voice"), None, &target);
    voice.setSubmenu(Some(&voices));
    menu.addItem(&voice);
    if let Some(live_video) = &target.ivars().live_video {
        let item = menu_item(mtm, ns_string!("Live Video (WebRTC)"), Some(sel!(toggleLiveVideo:)), &target);
        item.setState(tick(live_video.get()));
        menu.addItem(&item);
    }
    for (which, choice) in target.ivars().choices.iter().enumerate() {
        let submenu = NSMenu::new(mtm);
        submenu.setAutoenablesItems(false);
        for (index, (_, name)) in choice.options.iter().enumerate() {
            let option = menu_item(mtm, &NSString::from_str(name), Some(sel!(chooseOption:)), &target);
            option.setTag(choice_tag(which, index));
            submenu.addItem(&option);
        }
        tick_choice(&submenu, which, choice, &(choice.current)());
        let item = menu_item(mtm, &NSString::from_str(choice.title), None, &target);
        item.setSubmenu(Some(&submenu));
        menu.addItem(&item);
    }
    if !target.ivars().backend_models.is_empty() {
        let backends = NSMenu::new(mtm);
        backends.setAutoenablesItems(false);
        for (index, (_, name)) in target.ivars().backend_models.iter().enumerate() {
            let choice = menu_item(mtm, &NSString::from_str(name), Some(sel!(chooseBackend:)), &target);
            choice.setTag(FIRST_BACKEND_TAG + isize::try_from(index).unwrap_or(0));
            backends.addItem(&choice);
        }
        let current = (target.ivars().current_backend)();
        tick_backend(&backends, &target.ivars().backend_models, &current);
        backends.addItem(&NSMenuItem::separatorItem(mtm));
        let effort = menu_item(mtm, ns_string!(""), None, &target);
        effort.setView(Some(&effort_view(mtm, &target, split_backend(&current).1)));
        backends.addItem(&effort);
        // The submenu does not retain its delegate either; `StatusItem` keeps the target alive.
        backends.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        let backend = menu_item(mtm, ns_string!("Backend Model"), None, &target);
        backend.setSubmenu(Some(&backends));
        menu.addItem(&backend);
    }
    // Hidden until a newer version is known; see `menu_needs_update`.
    let update = menu_item(mtm, ns_string!(""), Some(sel!(openReleases:)), &target);
    update.setTag(UPDATE_ITEM_TAG);
    update.setHidden(true);
    menu.addItem(&update);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&menu_item(mtm, ns_string!("Quit OpenSkyDrive"), Some(sel!(quit:)), &target));
    // The menu does not retain its delegate; `StatusItem` keeps the target alive.
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    item.setMenu(Some(&menu));
    StatusItem { item, _target: target }
}

/// The tag of the language at `index` in [`Language::ALL`].
fn language_tag(index: usize) -> isize {
    FIRST_LANGUAGE_TAG + isize::try_from(index).unwrap_or(0)
}

/// The language whose menu item has `tag`.
fn language_for_tag(tag: isize) -> Option<Language> {
    let index = usize::try_from(tag.checked_sub(FIRST_LANGUAGE_TAG)?).ok()?;
    Language::ALL.get(index).copied()
}

/// The width and height of the effort slider's view in the menu.
const EFFORT_VIEW_SIZE: (f64, f64) = (240.0, 56.0);

/// The label above the effort slider, such as `Reasoning effort: Medium`.
fn effort_title(effort: &str) -> String {
    let name = match effort {
        "xhigh" => "Extra high".to_owned(),
        other => {
            let mut letters = other.chars();
            letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
        }
    };
    format!("Reasoning effort: {name}")
}

/// The effort at a slider position: one step per entry of [`EFFORTS`].
fn effort_at(value: f64) -> &'static str {
    let index =
        if value.is_finite() { value.round().clamp(0.0, (EFFORTS.len() - 1) as f64) as usize } else { 0 };
    EFFORTS[index]
}

/// A label and a slider with one notch per effort, set at `current`.
fn effort_view(mtm: MainThreadMarker, target: &MenuTarget, current: &str) -> Retained<NSView> {
    let (width, height) = EFFORT_VIEW_SIZE;
    let frame = |x: f64, y: f64, w: f64, h: f64| NSRect {
        origin: NSPoint { x, y },
        size: NSSize { width: w, height: h },
    };
    let view = NSView::initWithFrame(NSView::alloc(mtm), frame(0.0, 0.0, width, height));
    let label = NSTextField::labelWithString(&NSString::from_str(&effort_title(current)), mtm);
    label.setFrame(frame(20.0, 32.0, width - 36.0, 18.0));
    view.addSubview(&label);
    let position = EFFORTS.iter().position(|effort| *effort == current).unwrap_or(0) as f64;
    // SAFETY: the target implements `changeEffort:` and outlives the menu (see `StatusItem`).
    let slider = unsafe {
        NSSlider::sliderWithValue_minValue_maxValue_target_action(
            position,
            0.0,
            (EFFORTS.len() - 1) as f64,
            Some(target),
            Some(sel!(changeEffort:)),
            mtm,
        )
    };
    slider.setNumberOfTickMarks(EFFORTS.len() as isize);
    slider.setAllowsTickMarkValuesOnly(true);
    slider.setContinuous(true);
    slider.setFrame(frame(18.0, 6.0, width - 36.0, 24.0));
    view.addSubview(&slider);
    view
}

/// The tag of option `index` of the submenu of choice `which`.
fn choice_tag(which: usize, index: usize) -> isize {
    FIRST_CHOICE_TAG
        + isize::try_from(which).unwrap_or(0) * CHOICE_STRIDE
        + isize::try_from(index).unwrap_or(0)
}

/// Ticks `value` in the submenu of choice `which` and clears the others.
fn tick_choice(menu: &NSMenu, which: usize, choice: &Choice, value: &str) {
    for (index, (option, _)) in choice.options.iter().enumerate() {
        if let Some(item) = menu.itemWithTag(choice_tag(which, index)) {
            item.setState(tick(*option == value));
        }
    }
}

/// The position in the backend list of the menu item with `tag`.
fn backend_index(tag: isize) -> Option<usize> {
    usize::try_from(tag.checked_sub(FIRST_BACKEND_TAG)?).ok()
}

/// Ticks the model of `current` (`MODEL:EFFORT`) in the Backend Model submenu and clears
/// the others.
fn tick_backend(menu: &NSMenu, models: &[(&str, &str)], current: &str) {
    let current = split_backend(current).0;
    for (index, (model, _)) in models.iter().enumerate() {
        if let Some(item) = menu.itemWithTag(FIRST_BACKEND_TAG + isize::try_from(index).unwrap_or(0)) {
            item.setState(tick(*model == current));
        }
    }
}

/// The tag of the voice at `index` in [`VOICES`].
fn voice_tag(index: usize) -> isize {
    FIRST_VOICE_TAG + isize::try_from(index).unwrap_or(0)
}

/// The voice whose menu item has `tag`.
fn voice_for_tag(tag: isize) -> Option<&'static str> {
    let index = usize::try_from(tag.checked_sub(FIRST_VOICE_TAG)?).ok()?;
    VOICES.get(index).copied()
}

/// A voice's name as the menu shows it: `marin` becomes `Marin`.
fn voice_title(voice: &str) -> String {
    let mut letters = voice.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Ticks `voice` in the Voice submenu and clears the others.
fn tick_voice(menu: &NSMenu, voice: &str) {
    for (index, name) in VOICES.into_iter().enumerate() {
        if let Some(item) = menu.itemWithTag(voice_tag(index)) {
            item.setState(tick(name == voice));
        }
    }
}

/// The tick beside a menu item that is switched on.
fn tick(is_on: bool) -> NSControlStateValue {
    if is_on { NSControlStateValueOn } else { NSControlStateValueOff }
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &NSString,
    action: Option<objc2::runtime::Sel>,
    target: &MenuTarget,
) -> Retained<NSMenuItem> {
    // SAFETY: a standard initialiser with a valid title and an empty key equivalent; the
    // target implements the selectors passed here and outlives the menu (see `StatusItem`).
    unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            title,
            action,
            ns_string!(""),
        );
        item.setTarget(Some(target));
        item
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Language, VOICES, cost_title, language_for_tag, language_tag, update_title, voice_for_tag, voice_tag,
        voice_title,
    };

    #[test]
    fn every_voice_has_its_own_tag_and_a_capitalised_title() {
        for (index, voice) in VOICES.into_iter().enumerate() {
            assert_eq!(voice_for_tag(voice_tag(index)), Some(voice));
        }
        assert_eq!(voice_for_tag(voice_tag(VOICES.len())), None);
        assert_eq!(voice_for_tag(language_tag(0)), None);
        assert_eq!(voice_title("marin"), "Marin");
        assert_eq!(voice_title(""), "");
    }

    #[test]
    fn the_pause_line_says_what_it_will_do() {
        assert_eq!(super::pause_titles(false), ("OpenSkyDrive is listening", "Pause Listening (Esc Esc)"));
        assert_eq!(super::pause_titles(true), ("OpenSkyDrive is paused", "Resume Listening (Esc Esc)"));
    }

    #[test]
    fn the_effort_slider_has_one_step_per_effort() {
        assert_eq!(super::effort_at(0.0), "low");
        assert_eq!(super::effort_at(1.4), "medium");
        assert_eq!(super::effort_at(4.0), "max");
        assert_eq!(super::effort_at(9.0), "max");
        assert_eq!(super::effort_at(f64::NAN), "low");
        assert_eq!(super::effort_title("medium"), "Reasoning effort: Medium");
        assert_eq!(super::effort_title("xhigh"), "Reasoning effort: Extra high");
    }

    #[test]
    fn backend_tags_follow_the_list_and_no_others() {
        assert_eq!(super::backend_index(super::FIRST_BACKEND_TAG), Some(0));
        assert_eq!(super::backend_index(super::FIRST_BACKEND_TAG + 1), Some(1));
        assert_eq!(super::backend_index(voice_tag(0)), None);
    }

    #[test]
    fn the_cost_line_shows_the_summary() {
        assert_eq!(cost_title("$0.042"), "API cost since start: $0.042");
    }

    #[test]
    fn every_language_has_its_own_tag() {
        for (index, language) in Language::ALL.into_iter().enumerate() {
            assert_eq!(language_for_tag(language_tag(index)), Some(language));
        }
        assert_eq!(language_for_tag(1), None);
        assert_eq!(language_for_tag(language_tag(Language::ALL.len())), None);
    }

    #[test]
    fn the_update_line_names_the_version() {
        assert_eq!(update_title("0.2.0"), "Version 0.2.0 is available…");
    }
}
