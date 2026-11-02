use super::model::{Action, Entry};
use std::collections::HashMap;
use tauri::{
    AppHandle, Wry,
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu},
};

type Result<T> = tauri::Result<T>;
#[derive(Clone)]
pub struct Binding {
    pub action: Action,
    pub enabled: bool,
    pub check: Option<(CheckMenuItem<Wry>, bool)>,
}
pub struct NativeItem {
    model: Entry,
    handle: MenuItemKind<Wry>,
    children: Vec<NativeItem>,
}
impl NativeItem {
    fn create(app: &AppHandle, model: &Entry) -> Result<Self> {
        let children = model
            .children
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|entry| Self::create(app, entry))
            .collect::<Result<Vec<_>>>()?;
        let handle = if model.children.is_some() {
            let submenu = Submenu::with_id(app, &model.id, &model.text, model.enabled)?;
            for child in &children {
                submenu.append(child.item())?;
            }
            MenuItemKind::Submenu(submenu)
        } else if let Some(checked) = model.checked {
            MenuItemKind::Check(CheckMenuItem::with_id(
                app,
                &model.id,
                &model.text,
                model.enabled,
                checked,
                None::<&str>,
            )?)
        } else if model.text.is_empty() {
            MenuItemKind::Predefined(PredefinedMenuItem::separator(app)?)
        } else {
            MenuItemKind::MenuItem(MenuItem::with_id(
                app,
                &model.id,
                &model.text,
                model.enabled,
                None::<&str>,
            )?)
        };
        Ok(Self {
            model: model.clone(),
            handle,
            children,
        })
    }
    fn item(&self) -> &dyn IsMenuItem<Wry> {
        match &self.handle {
            MenuItemKind::MenuItem(item) => item,
            MenuItemKind::Check(item) => item,
            MenuItemKind::Submenu(item) => item,
            MenuItemKind::Predefined(item) => item,
            MenuItemKind::Icon(item) => item,
        }
    }
    fn reattach_label(&self, next: &Entry, allow_structure: bool) -> bool {
        // Muda 0.20 creates GTK submenu headings inside a box, while its
        // set_text calls GtkMenuItem.set_label, which leaves that child label
        // unchanged. Reattach only changed headings, and only after dismissal.
        cfg!(target_os = "linux")
            && allow_structure
            && self.model.children.is_some()
            && self.model.text != next.text
    }
    fn update(&mut self, app: &AppHandle, next: &Entry, allow_structure: bool) -> Result<()> {
        // Keep the catalogue and long labels fixed under the pointer. The two
        // bounded root controls remain live, with their action and availability
        // committed on this same UI turn so the displayed action stays truthful.
        let live_label = matches!(next.id.as_str(), "status" | "toggle");
        let allow_label = allow_structure || live_label;
        let mut effective = next.clone();
        if !allow_label && self.model.action != next.action {
            effective.action = self.model.action.clone();
            effective.enabled = false;
        }
        let next = &effective;
        let text_changed = allow_label && self.model.text != next.text;
        let enabled_changed = self.model.enabled != next.enabled;
        match &self.handle {
            MenuItemKind::MenuItem(item) => {
                if text_changed {
                    item.set_text(&next.text)?;
                }
                if enabled_changed {
                    item.set_enabled(next.enabled)?;
                }
            }
            MenuItemKind::Check(item) => {
                if text_changed {
                    item.set_text(&next.text)?;
                }
                if enabled_changed {
                    item.set_enabled(next.enabled)?;
                }
                if self.model.checked != next.checked {
                    item.set_checked(next.checked.unwrap_or(false))?;
                }
            }
            MenuItemKind::Submenu(item) => {
                if text_changed {
                    item.set_text(&next.text)?;
                }
                if enabled_changed {
                    item.set_enabled(next.enabled)?;
                }
                let entries = next.children.as_deref().unwrap_or_default();
                if self
                    .children
                    .iter()
                    .map(|child| &child.model.id)
                    .eq(entries.iter().map(|entry| &entry.id))
                {
                    for (index, (child, entry)) in self.children.iter_mut().zip(entries).enumerate()
                    {
                        if child.reattach_label(entry, allow_structure) {
                            let replacement = Self::create(app, entry)?;
                            item.remove(child.item())?;
                            item.insert(replacement.item(), index)?;
                            *child = replacement;
                        } else {
                            child.update(app, entry, allow_structure)?;
                        }
                    }
                } else if !allow_structure {
                    for child in &mut self.children {
                        if let Some(entry) = entries.iter().find(|entry| entry.id == child.model.id)
                        {
                            child.update(app, entry, false)?;
                        } else {
                            let mut unavailable = child.model.clone();
                            unavailable.enabled = false;
                            child.update(app, &unavailable, false)?;
                        }
                    }
                } else {
                    // Only structural changes replace submenu children. Traffic
                    // samples and checked states never rebuild the open menu.
                    let replacement = entries
                        .iter()
                        .map(|entry| Self::create(app, entry))
                        .collect::<Result<Vec<_>>>()?;
                    for child in &self.children {
                        item.remove(child.item())?;
                    }
                    for child in &replacement {
                        item.append(child.item())?;
                    }
                    self.children = replacement;
                }
            }
            _ => {}
        }
        let displayed_text = self.model.text.clone();
        self.model = next.clone();
        if !allow_label {
            self.model.text = displayed_text;
        }
        Ok(())
    }
    fn bindings(&self, bindings: &mut HashMap<String, Binding>) {
        if let Some(action) = &self.model.action {
            bindings.insert(
                self.model.id.clone(),
                Binding {
                    action: action.clone(),
                    enabled: self.model.enabled,
                    check: match (&self.handle, self.model.checked) {
                        (MenuItemKind::Check(item), Some(checked)) => Some((item.clone(), checked)),
                        _ => None,
                    },
                },
            );
        }
        for child in &self.children {
            child.bindings(bindings);
        }
    }
}
pub struct NativeMenu {
    pub menu: Menu<Wry>,
    items: Vec<NativeItem>,
}
impl NativeMenu {
    pub fn new(app: &AppHandle, entries: &[Entry]) -> Result<Self> {
        let menu = Menu::new(app)?;
        let items = entries
            .iter()
            .map(|entry| NativeItem::create(app, entry))
            .collect::<Result<Vec<_>>>()?;
        for item in &items {
            menu.append(item.item())?;
        }
        #[cfg(target_os = "macos")]
        {
            fn reserve_status_width(menu: &impl tauri::menu::ContextMenu) {
                let native = menu.inner_context().ns_menu();
                // Reserve room for every short connection-state label so
                // AppKit does not shrink the popup when connection completes.
                unsafe {
                    (&*native.cast::<objc2_app_kit::NSMenu>()).setMinimumWidth(200.0);
                }
            }
            reserve_status_width(&menu);
        }
        Ok(Self { menu, items })
    }
    pub fn update(
        &mut self,
        app: &AppHandle,
        entries: &[Entry],
        allow_structure: bool,
    ) -> Result<()> {
        for (index, (item, entry)) in self.items.iter_mut().zip(entries).enumerate() {
            if item.reattach_label(entry, allow_structure) {
                let replacement = NativeItem::create(app, entry)?;
                self.menu.remove(item.item())?;
                self.menu.insert(replacement.item(), index)?;
                *item = replacement;
            } else {
                item.update(app, entry, allow_structure)?;
            }
        }
        Ok(())
    }
    pub fn bindings(&self) -> HashMap<String, Binding> {
        let mut bindings = HashMap::new();
        for item in &self.items {
            item.bindings(&mut bindings);
        }
        bindings
    }
}
