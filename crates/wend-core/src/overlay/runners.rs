use std::{collections::BTreeMap, fmt::Write as _, num::NonZeroUsize};

use wend_harness::{ModelGroup, ModelOverrides, ModelTier, ReasoningVariant, RunnerUsage};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{
    Mode, TextAction,
    buffer::Buffer,
    text::{Direction, Motion},
};
use wend_ui::Handled;
use wend_widgets::{
    divider,
    window::{Fitted, Shape},
};

use super::{Overlay, Result};
use crate::{
    config::{Config, Runner, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind, RunnersAction, TextBoxAction},
        key::{Key, KeyCode},
    },
    output::{HarnessOutput, Output},
    text_box::{StyledText, TextBox},
};

const WIDTH: u8 = 80;
const MAX_HEIGHT: u16 = 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Overview,
    PickModel { tier: ModelTier },
    PickReasoning { tier: ModelTier, group: usize },
    CustomInput { tier: ModelTier },
}

/// Floating overlay for switching the project's active `[runners.<name>]` profile and picking
/// per-project model + reasoning-level overrides for the `orchestra`, `task`, and `worker` tiers.
///
/// After every public call `list` and `tiers` are read-only and never in insert mode, and
/// `editor` holds at most one line. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct RunnersOverlay {
    list: TextBox,
    tiers: TextBox,
    editor: TextBox,
    runners: Box<[(Box<str>, Runner)]>,
    active_runner: Box<str>,
    overrides: ModelOverrides,
    usage: BTreeMap<Box<str>, RunnerUsage>,
    models: Box<[ModelGroup]>,
    view: View,
    answer: Option<Output>,
}

impl RunnersOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut list = TextBox::new(empty, config, Target::Overlay(OverlayKind::Runners))?;
        let text = list.text_mut();
        text.set_read_only(true);
        text.set_growable();

        let mut tiers = TextBox::new(empty, config, Target::TextBox)?;
        tiers.text_mut().set_read_only(true);
        tiers.set_frozen(true);
        tiers.text_mut().set_growable();

        let mut editor = TextBox::new(empty, config, Target::Overlay(OverlayKind::Runners))?;
        let text = editor.text_mut();
        text.limit_lines(NonZeroUsize::MIN);
        text.set_growable();

        let mut overlay = Self {
            list,
            tiers,
            editor,
            runners: runner_entries(config),
            active_runner: config.harness.runner.clone(),
            overrides: ModelOverrides::default(),
            usage: BTreeMap::new(),
            models: Box::default(),
            view: View::Overview,
            answer: None,
        };
        overlay.rebuild_text();
        overlay.check_invariants();
        Ok(overlay)
    }

    pub(crate) fn open(
        &mut self,
        active_runner: &str,
        overrides: ModelOverrides,
        usage: BTreeMap<Box<str>, RunnerUsage>,
        models: &[ModelGroup],
    ) {
        self.active_runner = active_runner.into();
        self.overrides = overrides;
        self.usage = usage;
        self.models = Box::from(models);
        self.view = View::Overview;
        self.answer = None;
        self.rebuild_text();
        self.check_invariants();
    }

    /// Updates discovered models in place if this overlay is showing `runner`.
    pub(crate) fn set_models(&mut self, runner: &str, groups: &[ModelGroup]) {
        if &*self.active_runner != runner {
            return;
        }
        self.models = Box::from(groups);
        if let View::PickReasoning { group, tier } = self.view
            && group >= self.models.len()
        {
            self.view = View::PickModel { tier };
        }
        self.rebuild_text();
        self.check_invariants();
    }

    fn active_profile(&self) -> Option<&Runner> {
        self.runners
            .iter()
            .find(|(name, _)| **name == *self.active_runner)
            .map(|(_, runner)| runner)
    }

    fn rebuild_text(&mut self) {
        match self.view {
            View::Overview => self.rebuild_overview(),
            View::PickModel { tier } => self.rebuild_model_picker(tier),
            View::PickReasoning { tier, group } => self.rebuild_reasoning_picker(tier, group),
            View::CustomInput { tier } => self.rebuild_custom_input(tier),
        }
    }

    fn rebuild_overview(&mut self) {
        let mut styled = StyledText::new();
        for (index, (name, runner)) in self.runners.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            let is_active = **name == *self.active_runner;
            if is_active {
                styled.push_styled("● ", Tag::DiffAdded);
                styled.push_styled(name, Tag::DiffAdded);
            } else {
                styled.push("  ");
                styled.push_styled(name, Tag::Info);
            }
            styled.push_styled(&format!("  {}", runner.command), Tag::LineNumber);
        }
        if styled.is_empty() {
            styled.push_styled("(no [runners.<name>] profiles configured)", Tag::LineNumber);
        }
        styled.apply(&mut self.list);

        let profile = self.active_profile();
        let mut tier_text = StyledText::new();
        for (index, (key, tier, profile_model)) in [
            (
                "o",
                ModelTier::Orchestra,
                profile.and_then(Runner::orchestra_model),
            ),
            ("t", ModelTier::Task, profile.and_then(Runner::task_model)),
            (
                "w",
                ModelTier::Worker,
                profile.and_then(Runner::worker_model),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                tier_text.newline();
            }
            tier_text.push_styled(&format!("[{key}] "), Tag::Info);
            tier_text.push_styled(&format!("{:<10}", tier_label(tier)), Tag::Plain);
            if let Some(override_model) = self.overrides.get(tier) {
                tier_text.push_styled(override_model, Tag::DiffAdded);
                tier_text.push_styled("  (project)", Tag::LineNumber);
            } else {
                tier_text.push_styled(profile_model.unwrap_or("default"), Tag::LineNumber);
            }
        }
        tier_text.apply(&mut self.tiers);
        let text = self.editor.text_mut();
        text.set_read_only(true);
        text.set_mode(Mode::Normal);
    }

    fn rebuild_model_picker(&mut self, tier: ModelTier) {
        let mut styled = StyledText::new();
        styled.push_styled("(use profile default)", Tag::LineNumber);
        for group in &self.models {
            styled.newline();
            styled.push_styled(&group.base, Tag::Info);
            if group.variants.len() > 1 {
                styled.push_styled(&format_variant_levels(&group.variants), Tag::LineNumber);
            }
        }
        styled.newline();
        styled.push_styled("(type custom model id…)", Tag::LineNumber);
        styled.apply(&mut self.list);

        let mut header = StyledText::new();
        header.push_styled(
            &format!("Pick {} model for {}", tier_label(tier), self.active_runner),
            Tag::Info,
        );
        header.apply(&mut self.tiers);
    }

    fn rebuild_reasoning_picker(&mut self, tier: ModelTier, group_index: usize) {
        let Some(group) = self.models.get(group_index) else {
            self.view = View::PickModel { tier };
            self.rebuild_model_picker(tier);
            return;
        };
        let current = self.overrides.get(tier);
        let mut styled = StyledText::new();
        for (index, variant) in group.variants.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            let is_current = current == Some(variant.value.as_ref());
            if is_current {
                styled.push_styled("● ", Tag::DiffAdded);
                styled.push_styled(&variant.level, Tag::DiffAdded);
            } else {
                styled.push("  ");
                styled.push_styled(&variant.level, Tag::Info);
            }
        }
        styled.apply(&mut self.list);

        let mut header = StyledText::new();
        header.push_styled(
            &format!("{} · {} reasoning level", tier_label(tier), group.base),
            Tag::Info,
        );
        header.apply(&mut self.tiers);
    }

    fn rebuild_custom_input(&mut self, tier: ModelTier) {
        let mut header = StyledText::new();
        header.push_styled(
            &format!(
                "Custom {} model (Enter save, empty clears):",
                tier_label(tier)
            ),
            Tag::Info,
        );
        header.apply(&mut self.tiers);
    }

    fn open_tier_picker(&mut self, tier: ModelTier) {
        if self.models.is_empty() {
            self.start_custom_input(tier);
        } else {
            self.view = View::PickModel { tier };
            self.rebuild_text();
        }
    }

    fn start_custom_input(&mut self, tier: ModelTier) {
        self.view = View::CustomInput { tier };
        self.rebuild_text();
        self.editor.text_mut().set_read_only(false);
        let existing = self.overrides.get(tier).unwrap_or("");
        drop(self.editor.open_buffer(Buffer::from(existing)));
        self.editor
            .perform(TextBoxAction::Text(TextAction::Motion(Motion::Line(
                Direction::Forward,
            ))));
        self.editor
            .perform(TextBoxAction::Text(TextAction::CollapseEnd));
        self.editor.text_mut().set_mode(Mode::Insert);
    }

    fn commit_override(&mut self, tier: ModelTier, value: Option<Box<str>>) {
        self.overrides.set(tier, value.clone());
        self.answer = Some(Output::Harness(HarnessOutput::SetModelOverride {
            tier,
            model: value,
        }));
        self.view = View::Overview;
        self.rebuild_text();
    }

    fn finish_custom_input(&mut self, tier: ModelTier) {
        let raw = self.editor.text().buffer().rope().to_string();
        let trimmed = raw.trim();
        let value = (!trimmed.is_empty()).then(|| Box::<str>::from(trimmed));
        self.commit_override(tier, value);
    }

    fn handle_model_pick(&mut self, tier: ModelTier) -> Handled {
        let row = self.list.text().head_line();
        if row == 0 {
            self.commit_override(tier, None);
            return Handled::Close;
        }
        let group_index = row - 1;
        if let Some(group) = self.models.get(group_index) {
            if group.variants.len() == 1 {
                let value = group.variants[0].value.clone();
                self.commit_override(tier, Some(value));
                return Handled::Close;
            }
            self.view = View::PickReasoning {
                tier,
                group: group_index,
            };
            self.rebuild_text();
            return Handled::Consumed;
        }
        self.start_custom_input(tier);
        Handled::Consumed
    }

    fn handle_reasoning_pick(&mut self, tier: ModelTier, group_index: usize) -> Handled {
        let row = self.list.text().head_line();
        if let Some(variant) = self
            .models
            .get(group_index)
            .and_then(|group| group.variants.get(row))
        {
            let value = variant.value.clone();
            self.commit_override(tier, Some(value));
            return Handled::Close;
        }
        Handled::Consumed
    }
}

impl Overlay for RunnersOverlay {
    fn title(&self) -> &'static str {
        match self.view {
            View::Overview => "Runners",
            View::PickModel { .. } => "Select Model",
            View::PickReasoning { .. } => "Reasoning Level",
            View::CustomInput { .. } => "Custom Model",
        }
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some(match self.view {
            View::Overview => "Enter pick · o/t/w model · r refresh · Esc close",
            View::PickModel { .. } => "Enter pick · Esc back",
            View::PickReasoning { .. } => "Enter apply · Esc back",
            View::CustomInput { .. } => "Enter save · Esc cancel",
        })
    }

    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if let View::CustomInput { tier } = self.view {
            if key.code == KeyCode::Esc {
                self.view = View::Overview;
                self.rebuild_text();
                self.check_invariants();
                return Ok(Handled::Consumed);
            }
            let handled = self.editor.key_press(key, requests);
            let pick = Action::Overlay(OverlayAction::Runners(RunnersAction::Pick));
            if requests.contains(&pick) {
                requests.retain(|action| *action != pick);
                self.finish_custom_input(tier);
                self.check_invariants();
                return Ok(Handled::Close);
            }
            self.check_invariants();
            return Ok(handled);
        }

        // A key that a combo is waiting for is the list's, whatever it does here by itself
        let is_own_key = !self.list.is_combo_pending();
        if is_own_key && key == Key::new(KeyCode::Esc) && self.list.text().mode() == Mode::Normal {
            match self.view {
                View::PickReasoning { tier, .. } => {
                    self.view = View::PickModel { tier };
                    self.rebuild_text();
                    self.check_invariants();
                    return Ok(Handled::Consumed);
                }
                View::PickModel { .. } => {
                    self.view = View::Overview;
                    self.rebuild_text();
                    self.check_invariants();
                    return Ok(Handled::Consumed);
                }
                View::Overview | View::CustomInput { .. } => {}
            }
        }

        if is_own_key && self.view == View::Overview && key == Key::new(KeyCode::Char('r')) {
            self.answer = Some(Output::Harness(HarnessOutput::FetchModels {
                runner: self.active_runner.clone(),
            }));
            self.check_invariants();
            return Ok(Handled::Consumed);
        }

        let handled = self.list.key_press(key, requests);
        if self.list.text().mode() == Mode::Insert {
            self.list.text_mut().set_mode(Mode::Normal);
        }
        let action = requests.iter().find_map(|entry| {
            if let Action::Overlay(OverlayAction::Runners(action)) = entry {
                Some(*action)
            } else {
                None
            }
        });
        let Some(action) = action else {
            self.check_invariants();
            return Ok(handled);
        };
        requests.retain(|entry| !matches!(entry, Action::Overlay(OverlayAction::Runners(_))));

        let outcome = match (self.view, action) {
            (View::Overview, RunnersAction::Pick) => {
                if let Some((name, _)) = self.runners.get(self.list.text().head_line()) {
                    self.active_runner = name.clone();
                    self.answer = Some(Output::Harness(HarnessOutput::SelectRunner(name.clone())));
                }
                Handled::Close
            }
            (View::Overview, RunnersAction::EditOrchestraModel) => {
                self.open_tier_picker(ModelTier::Orchestra);
                Handled::Consumed
            }
            (View::Overview, RunnersAction::EditTaskModel) => {
                self.open_tier_picker(ModelTier::Task);
                Handled::Consumed
            }
            (View::Overview, RunnersAction::EditWorkerModel) => {
                self.open_tier_picker(ModelTier::Worker);
                Handled::Consumed
            }
            (View::PickModel { tier }, RunnersAction::Pick) => self.handle_model_pick(tier),
            (View::PickReasoning { tier, group }, RunnersAction::Pick) => {
                self.handle_reasoning_pick(tier, group)
            }
            _ => Handled::Consumed,
        };
        self.check_invariants();
        Ok(outcome)
    }

    fn close(&mut self) -> Option<Output> {
        self.view = View::Overview;
        let text = self.editor.text_mut();
        text.set_read_only(true);
        text.set_mode(Mode::Normal);
        self.check_invariants();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.list.set_config(config)?;
        self.tiers.set_config(config)?;
        self.editor.set_config(config)?;
        self.runners = runner_entries(config);
        self.rebuild_text();
        self.check_invariants();
        Ok(())
    }

    fn take_output(&mut self) -> Option<Output> {
        self.answer.take()
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.list.check_invariants();
        self.tiers.check_invariants();
        self.editor.check_invariants();
        assert!(self.list.text().is_read_only(), "runner list is read-only");
        assert!(
            self.tiers.text().is_read_only(),
            "runner tiers box is read-only"
        );
        assert!(
            self.list.text().mode() != Mode::Insert && self.tiers.text().mode() != Mode::Insert,
            "runner read-only boxes never enter insert mode"
        );
        assert!(
            self.editor.text().buffer().rope().line_len() <= 1,
            "runner model editor holds at most one line"
        );
    }
}

impl Element for RunnersOverlay {
    fn is_dirty(&self) -> bool {
        match self.view {
            View::Overview | View::PickModel { .. } | View::PickReasoning { .. } => {
                self.list.is_dirty() || self.tiers.is_dirty()
            }
            View::CustomInput { .. } => self.tiers.is_dirty() || self.editor.is_dirty(),
        }
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        match self.view {
            View::Overview => {
                let list_rows = self.list.rows(cols, max.saturating_sub(4)).max(1);
                list_rows.saturating_add(4).min(max)
            }
            View::PickModel { .. } | View::PickReasoning { .. } => {
                let list_rows = self.list.rows(cols, max.saturating_sub(2)).max(1);
                list_rows.saturating_add(2).min(max)
            }
            View::CustomInput { .. } => 3u16.min(max),
        }
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        match self.view {
            View::Overview => {
                let (top, below) = rect.split_bottom(4);
                let (div, bottom) = below.split_top(1);
                canvas.child(&mut self.list, top);
                divider::draw(div, canvas);
                canvas.child(&mut self.tiers, bottom);
            }
            View::PickModel { .. } | View::PickReasoning { .. } => {
                let (header, below) = rect.split_top(1);
                let (div, body) = below.split_top(1);
                canvas.child(&mut self.tiers, header);
                divider::draw(div, canvas);
                canvas.child(&mut self.list, body);
            }
            View::CustomInput { .. } => {
                let (header, below) = rect.split_top(1);
                let (div, input) = below.split_top(1);
                canvas.child(&mut self.tiers, header);
                divider::draw(div, canvas);
                canvas.child(&mut self.editor, input);
            }
        }
    }
}

fn format_variant_levels(variants: &[ReasoningVariant]) -> String {
    let mut levels = String::from("  [");
    for (index, variant) in variants.iter().enumerate() {
        if index > 0 {
            levels.push_str(" · ");
        }
        let _ = write!(levels, "{}", variant.level);
    }
    levels.push(']');
    levels
}

fn runner_entries(config: &Config) -> Box<[(Box<str>, Runner)]> {
    config
        .runners
        .iter()
        .map(|(name, runner)| (Box::from(name), runner.clone()))
        .collect()
}

const fn tier_label(tier: ModelTier) -> &'static str {
    match tier {
        ModelTier::Orchestra => "orchestra",
        ModelTier::Task => "task",
        ModelTier::Worker => "worker",
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe;

    fn press(overlay: &mut RunnersOverlay, code: KeyCode) -> Handled {
        let mut requests = Vec::new();
        overlay
            .key_press(Key::new(code), &mut requests)
            .expect("runners overlay handles key")
    }

    #[test]
    fn picking_a_runner_emits_select_runner_and_closes() {
        let config = Config::default();
        let mut overlay = RunnersOverlay::new(&config).expect("default config builds overlay");
        overlay.open("agy", ModelOverrides::default(), BTreeMap::new(), &[]);
        probe::draw(&mut overlay.list, Rect::new(0, 0, Area::new(120, 10)));

        let list_text = overlay.list.text().buffer().rope().to_string();
        assert!(list_text.contains("● agy"));

        // Move down to the second runner (`opencode`) and press Enter.
        assert_eq!(press(&mut overlay, KeyCode::Char('j')), Handled::Consumed);
        assert_eq!(press(&mut overlay, KeyCode::Enter), Handled::Close);
        assert!(matches!(
            overlay.take_output(),
            Some(Output::Harness(HarnessOutput::SelectRunner(name))) if &*name == "opencode"
        ));
    }

    #[test]
    fn picking_grouped_model_and_reasoning_level_emits_override() {
        let config = Config::default();
        let mut overlay = RunnersOverlay::new(&config).expect("default config builds overlay");
        let groups = [ModelGroup {
            base: "Gemini Neon".into(),
            variants: Box::new([
                ReasoningVariant {
                    level: "Low".into(),
                    value: "Gemini Neon (Low)".into(),
                },
                ReasoningVariant {
                    level: "High".into(),
                    value: "Gemini Neon (High)".into(),
                },
            ]),
        }];
        overlay.open("agy", ModelOverrides::default(), BTreeMap::new(), &groups);
        probe::draw(&mut overlay.list, Rect::new(0, 0, Area::new(120, 10)));

        // Press `o` to pick orchestra model -> moves to grouped model list
        assert_eq!(press(&mut overlay, KeyCode::Char('o')), Handled::Consumed);
        assert_eq!(overlay.title(), "Select Model");
        // Move down past `(use profile default)` to `Gemini Neon` and pick it
        assert_eq!(press(&mut overlay, KeyCode::Char('j')), Handled::Consumed);
        assert_eq!(press(&mut overlay, KeyCode::Enter), Handled::Consumed);
        assert_eq!(overlay.title(), "Reasoning Level");
        // Move down from `Low` to `High` and apply
        assert_eq!(press(&mut overlay, KeyCode::Char('j')), Handled::Consumed);
        assert_eq!(press(&mut overlay, KeyCode::Enter), Handled::Close);
        assert!(matches!(
            overlay.take_output(),
            Some(Output::Harness(HarnessOutput::SetModelOverride {
                tier: ModelTier::Orchestra,
                model: Some(model),
            })) if &*model == "Gemini Neon (High)"
        ));
    }

    #[test]
    fn custom_input_fallback_when_no_models_discovered() {
        let config = Config::default();
        let mut overlay = RunnersOverlay::new(&config).expect("default config builds overlay");
        overlay.open("agy", ModelOverrides::default(), BTreeMap::new(), &[]);

        assert_eq!(press(&mut overlay, KeyCode::Char('o')), Handled::Consumed);
        assert_eq!(overlay.title(), "Custom Model");
        for ch in "gemini-pro".chars() {
            let _ = press(&mut overlay, KeyCode::Char(ch));
        }
        assert_eq!(press(&mut overlay, KeyCode::Enter), Handled::Close);
        assert!(matches!(
            overlay.take_output(),
            Some(Output::Harness(HarnessOutput::SetModelOverride {
                tier: ModelTier::Orchestra,
                model: Some(model),
            })) if &*model == "gemini-pro"
        ));
    }

    #[test]
    fn the_second_key_of_a_combo_is_not_the_windows() {
        let config = Config::default();
        let mut overlay = RunnersOverlay::new(&config).expect("default config builds overlay");
        let groups = [ModelGroup {
            base: "Gemini Neon".into(),
            variants: Box::default(),
        }];
        overlay.open("agy", ModelOverrides::default(), BTreeMap::new(), &groups);
        probe::draw(&mut overlay.list, Rect::new(0, 0, Area::new(120, 10)));

        press(&mut overlay, KeyCode::Char('f'));
        press(&mut overlay, KeyCode::Char('r'));
        assert!(overlay.take_output().is_none(), "`fr` fetched the models");

        press(&mut overlay, KeyCode::Char('o'));
        assert_eq!(overlay.title(), "Select Model");
        press(&mut overlay, KeyCode::Char('g'));
        press(&mut overlay, KeyCode::Esc);
        assert_eq!(overlay.title(), "Select Model", "`g<esc>` went back");
    }
}
