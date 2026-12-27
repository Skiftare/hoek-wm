//! Explicit future panel-widget selection. Edits only the fixed first-party
//! ordered widget array, never executable names, actions or runtime state.
//! Selection preview is read-only. Apply is for NEXT activation.
use super::{error, formatted, set_value, SettingsEditor};
use crate::{Config, ConfigError, PanelWidget};
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelWidgetSelection {
    /// Inherit stock order by removing only the widgets leaf.
    Default,
    /// Explicit order/subset. An empty array disables the module strip.
    Explicit(Vec<PanelWidget>),
}

pub struct PanelWidgetPreview {
    path: PathBuf,
    original: Option<Vec<u8>>,
    candidate: Vec<u8>,
    config: Config,
    before: Vec<PanelWidget>,
    after: Vec<PanelWidget>,
    selection: PanelWidgetSelection,
    changed: bool,
}

impl PanelWidgetPreview {
    pub fn before(&self) -> &[PanelWidget] { &self.before }
    pub fn after(&self) -> &[PanelWidget] { &self.after }
    pub fn selection(&self) -> &PanelWidgetSelection { &self.selection }
    pub fn changed(&self) -> bool { self.changed }
}

pub struct PanelWidgetEditor {
    inner: SettingsEditor,
    selection: PanelWidgetSelection,
}

/// Read literal selection, distinguishing explicit stock order from absence.
fn parse_document(original: Option<&[u8]>) -> Result<(DocumentMut, bool), ConfigError> {
    let source = original.map(std::str::from_utf8).transpose()
        .map_err(|_| error("Settings editor requires UTF-8 TOML"))?.unwrap_or("");
    let had_bom = source.starts_with('\u{feff}');
    let doc = source.trim_start_matches('\u{feff}').parse()
        .map_err(|e| error(format!("Cannot edit TOML: {e}")))?;
    Ok((doc, had_bom))
}

fn read_selection(doc: &DocumentMut, config: &Config) -> Result<PanelWidgetSelection, ConfigError> {
    let Some(panel) = doc.as_table().get("panel") else {
        return Ok(PanelWidgetSelection::Default);
    };
    let table = panel.as_table_like()
        .ok_or_else(|| error("Cannot edit panel; expected TOML table"))?;
    let Some(item) = table.get("widgets") else {
        return Ok(PanelWidgetSelection::Default);
    };
    if item.as_value().and_then(Value::as_array).is_none() {
        return Err(error("Cannot edit panel.widgets; expected array"));
    }
    Ok(PanelWidgetSelection::Explicit(config.panel.widgets.clone()))
}

/// The outer leaf decoration is preserved by set_value. Internal array
/// comments cannot be safely assigned to moved/deleted entries by this
/// simple editor. Refuse rewriting such arrays rather than lose notes.
fn ensure_no_internal_comments(value: &Value) -> Result<(), ConfigError> {
    let mut without_outer = value.clone();
    *without_outer.decor_mut() = Default::default();
    if without_outer.to_string().contains('#') {
        return Err(error("panel.widgets has comments inside its array; edit manually to preserve those comments"));
    }
    Ok(())
}

impl PanelWidgetEditor {
    pub fn open(path: Option<&Path>) -> Result<Self, ConfigError> {
        let inner = SettingsEditor::open(path)?;
        let (doc, _) = parse_document(inner.original.as_deref())?;
        let selection = read_selection(&doc, &inner.config)?;
        Ok(Self { inner, selection })
    }

    pub fn path(&self) -> &Path { self.inner.path() }
    pub fn selection(&self) -> PanelWidgetSelection { self.selection.clone() }
    pub fn widgets(&self) -> &[PanelWidget] { &self.inner.config.panel.widgets }

    /// Prepare a validated preview with explicit requested selection. No directory
    /// creation, file mutation, runtime window/monitor command, or redraw.
    pub fn preview(&self, selection: PanelWidgetSelection) -> Result<PanelWidgetPreview, ConfigError> {
        let before = self.widgets().to_vec();
        let mut desired = self.inner.config.clone();
        desired.panel.widgets = match &selection {
            PanelWidgetSelection::Default => PanelWidget::DEFAULT_ORDER.to_vec(),
            PanelWidgetSelection::Explicit(widgets) => widgets.clone(),
        };
        desired.validate()?;
        let after = desired.panel.widgets.clone();
        if self.selection == selection {
            return Ok(PanelWidgetPreview {
                path: self.inner.path.clone(), original: self.inner.original.clone(),
                candidate: self.inner.original.clone().unwrap_or_default(),
                config: desired, before, after, selection, changed: false,
            });
        }
        let (mut doc, had_bom) = parse_document(self.inner.original.as_deref())?;
        if let Some(panel) = doc.as_table().get("panel") {
            let table = panel.as_table_like().ok_or_else(|| error("Cannot edit panel; expected TOML table"))?;
            if let Some(existing) = table.get("widgets") {
                let value = existing.as_value().ok_or_else(|| error("Cannot edit panel.widgets; expected array"))?;
                ensure_no_internal_comments(value)?;
            }
        }
        match &selection {
            PanelWidgetSelection::Default => {
                if let Some(panel) = doc.as_table_mut().get_mut("panel") {
                    let table = panel.as_table_like_mut().ok_or_else(|| error("Cannot edit panel; expected TOML table"))?;
                    // Explicit Reset removes only this leaf, including its
                    // attached outer comment; unrelated comments remain.
                    table.remove("widgets");
                }
            }
            PanelWidgetSelection::Explicit(widgets) => {
                let mut array = Array::new();
                for widget in widgets {
                    array.push(widget.slug());
                }
                set_value(&mut doc, &["panel"], "widgets", Value::Array(array))?;
            }
        }
        let text = formatted(&doc, had_bom);
        let updated = Config::from_toml(&text)?;
        if updated != desired {
            return Err(error("Widget selection would change an unrelated configuration value; edit manually"));
        }
        if read_selection(&doc, &updated)? != selection {
            return Err(error("Widget selection would not round trip; edit manually"));
        }
        let candidate = text.into_bytes();
        if candidate.len() as u64 > super::MAX_CONFIG_BYTES {
            return Err(error("Edited configuration exceeds the 1 MiB settings limit"));
        }
        Ok(PanelWidgetPreview {
            path: self.inner.path.clone(), original: self.inner.original.clone(),
            candidate, config: updated, before, after, selection, changed: true,
        })
    }

    /// Explicit Apply after presenting a preview. This writes configuration
    /// only; close/restart the session deliberately to activate the change.
    pub fn apply(&mut self, preview: PanelWidgetPreview) -> Result<(), ConfigError> {
        if preview.path != self.inner.path || preview.original != self.inner.original {
            return Err(error("Widget preview belongs to a different or stale settings snapshot; reopen and preview again"));
        }
        self.inner.ensure_unchanged()?;
        if !preview.changed { return Ok(()); }
        self.inner.commit_validated_bytes(preview.candidate, preview.config)?;
        self.selection = preview.selection;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PanelWidget::*;
    use std::fs;

    fn fixture(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, text).unwrap();
        (dir, p)
    }

    #[test]
    fn preview_apply_selected_order_preserves_other_configuration_and_comments() {
        let source = "\u{feff}# saved config\n[panel]\nenabled=true\nedge='bottom'\nwidgets = ['workspaces','clock'] # selected modules\n[[panel.monitors]]\nselector='primary'\nheight_px=41 # laptop\n[layout]\ndefault_width_percent=57 # manual\n[theme]\npreset='paper'\n[hotkeys.bindings]\ngrow='Mod+F10' # custom key\n";
        let (_d, p) = fixture(source);
        let mut e = PanelWidgetEditor::open(Some(&p)).unwrap();
        assert_eq!(e.widgets(), &[Workspaces, Clock]);
        assert_eq!(e.selection(), PanelWidgetSelection::Explicit(vec![Workspaces, Clock]));
        let wanted = PanelWidgetSelection::Explicit(vec![Controller, ManagedCount, Clock, Battery]);
        let preview = e.preview(wanted.clone()).unwrap();
        assert!(preview.changed());
        assert_eq!(preview.before(), &[Workspaces, Clock]);
        assert_eq!(preview.after(), &[Controller, ManagedCount, Clock, Battery]);
        assert_eq!(preview.selection(), &wanted);
        assert_eq!(fs::read_to_string(&p).unwrap(), source);
        e.apply(preview).unwrap();
        let saved = fs::read_to_string(&p).unwrap();
        assert!(saved.starts_with('\u{feff}'));
        for kept in ["# saved config", "# selected modules", "height_px=41 # laptop", "default_width_percent=57 # manual", "preset='paper'", "grow='Mod+F10' # custom key"] {
            assert!(saved.contains(kept), "missing {kept}");
        }
        let mut expected = Config::from_toml(source).unwrap();
        expected.panel.widgets = vec![Controller, ManagedCount, Clock, Battery];
        assert_eq!(Config::from_toml(&saved).unwrap(), expected);
        assert_eq!(e.selection(), wanted);
    }

    #[test]
    fn explicit_stock_and_empty_are_distinct_from_reset() {
        let (_d, p) = fixture("# first\n[panel]\nheight_px=39 # keep\n");
        let mut e = PanelWidgetEditor::open(Some(&p)).unwrap();
        assert_eq!(e.selection(), PanelWidgetSelection::Default);
        let preview = e.preview(PanelWidgetSelection::Explicit(PanelWidget::DEFAULT_ORDER.to_vec())).unwrap();
        assert!(preview.changed());
        assert_eq!(preview.before(), preview.after());
        e.apply(preview).unwrap();
        assert!(fs::read_to_string(&p).unwrap().contains("widgets"));
        let explicit = PanelWidgetSelection::Explicit(vec![]);
        let preview = e.preview(explicit.clone()).unwrap();
        e.apply(preview).unwrap();
        assert!(e.widgets().is_empty());
        assert_eq!(e.selection(), explicit);
        assert!(Config::from_toml(&fs::read_to_string(&p).unwrap()).unwrap().panel.widgets.is_empty());
        let reset = e.preview(PanelWidgetSelection::Default).unwrap();
        assert_eq!(reset.after(), &PanelWidget::DEFAULT_ORDER);
        e.apply(reset).unwrap();
        let saved = fs::read_to_string(&p).unwrap();
        assert!(!saved.contains("widgets"));
        assert!(saved.contains("# first"));
        assert!(saved.contains("height_px=39 # keep"));
        assert_eq!(e.selection(), PanelWidgetSelection::Default);
    }

    #[test]
    fn no_op_invalid_stale_and_wrong_snapshot_do_not_overwrite() {
        let source = "[panel]\nwidgets=['workspaces','clock']\n";
        let (_d, p) = fixture(source);
        let mut e = PanelWidgetEditor::open(Some(&p)).unwrap();
        let same = e.preview(e.selection()).unwrap();
        assert!(!same.changed());
        e.apply(same).unwrap();
        for list in [vec![Clock, Controller], vec![Clock, Clock], vec![Workspaces, ManagedCount, Controller, Battery, Clock, Clock]] {
            assert!(e.preview(PanelWidgetSelection::Explicit(list)).is_err());
        }
        let (_other, q) = fixture(source);
        let different = PanelWidgetEditor::open(Some(&q)).unwrap();
        let wrong = different.preview(PanelWidgetSelection::Default).unwrap();
        assert!(e.apply(wrong).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), source);
        assert_eq!(fs::read_to_string(&q).unwrap(), source);
        let valid = e.preview(PanelWidgetSelection::Explicit(vec![Battery])).unwrap();
        fs::write(&p, "# changed externally\n").unwrap();
        assert!(e.apply(valid).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "# changed externally\n");
    }

    #[test]
    fn internal_array_comments_are_never_silently_discarded() {
        let source = "[panel]\nwidgets=[\n  'workspaces', # native desktops\n  'clock', # time\n]\n";
        let (_d, p) = fixture(source);
        let mut e = PanelWidgetEditor::open(Some(&p)).unwrap();
        let same = e.preview(e.selection()).unwrap();
        e.apply(same).unwrap();
        assert!(e.preview(PanelWidgetSelection::Explicit(vec![Clock])).is_err());
        assert!(e.preview(PanelWidgetSelection::Default).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), source);
    }

    #[test]
    fn absent_path_preview_and_default_noop_never_create_directory() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("new").join("config.toml");
        let mut e = PanelWidgetEditor {
            inner: SettingsEditor { path:p.clone(), original:None, config:Config::default() },
            selection: PanelWidgetSelection::Default,
        };
        let reset = e.preview(PanelWidgetSelection::Default).unwrap();
        e.apply(reset).unwrap();
        assert!(!p.parent().unwrap().exists());
        let explicit = e.preview(PanelWidgetSelection::Explicit(vec![])).unwrap();
        assert!(!p.exists());
        e.apply(explicit).unwrap();
        let saved = Config::from_toml(&fs::read_to_string(p).unwrap()).unwrap();
        assert!(saved.panel.widgets.is_empty());
    }
}
