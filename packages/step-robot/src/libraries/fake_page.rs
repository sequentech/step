// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A scripted page for the page helpers that are generic over
//! [`Surface`]: the Rust form of the Python tests' fake pages.
//!
//! Each selector has a count, a visibility, a text and a value; a selector
//! the script does not name matches nothing. Every call is logged, and a click
//! or a wait may run a step that changes the page, as the portal would.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{json, Value};

use crate::browser::session::{Elements, Surface};
use crate::browser::Error;

/// What one selector matches.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// How many elements match.
    pub count: usize,
    /// Whether they are visible.
    pub visible: bool,
    /// Their inner text.
    pub text: String,
    /// Their attributes.
    pub attributes: HashMap<String, String>,
    /// Whether they are checked.
    pub checked: bool,
}

/// A change the page makes after an action.
pub type Step = Rc<dyn Fn(&mut State)>;

/// A change the page makes after a visibility read, given the reads so far.
pub type ReadStep = Rc<dyn Fn(&mut State, usize)>;

/// The page's state.
#[derive(Default)]
pub struct State {
    /// What each selector matches.
    pub shown: HashMap<String, Shown>,
    /// Every call, in order: `count <selector>`, `click <selector>`,
    /// `fill <selector>`, `type <selector>`, `wait <selector>`,
    /// `visible <selector>`, `evaluate <expression>`, `timeout`,
    /// `attribute <selector> <name>`, `press <selector> <key>`, `key <key>`.
    pub calls: Vec<String>,
    /// What each filled field holds.
    pub values: HashMap<String, String>,
    /// Steps run after a click on the selector.
    pub on_click: HashMap<String, Step>,
    /// A step run on each `wait_for_timeout`.
    pub on_wait: Option<Step>,
    /// Steps run when the selector is waited for, before it is read.
    pub on_wait_visible: HashMap<String, Step>,
    /// Steps run after the selector's visibility was read, with the number of reads so far.
    pub on_visible: HashMap<String, ReadStep>,
    /// How often each selector's visibility was read.
    pub reads: HashMap<String, usize>,
    /// The clock `monotonic` returns, advanced by `tick` on each read.
    pub clock: f64,
    /// Seconds per clock read; 0 keeps real time out of the test.
    pub tick: f64,
}

impl State {
    /// Shows `count` visible elements with `text` for `selector`.
    pub fn show(&mut self, selector: &str, text: &str) {
        self.shown.insert(
            selector.to_string(),
            Shown {
                count: 1,
                visible: true,
                text: text.to_string(),
                ..Shown::default()
            },
        );
    }

    /// Attaches one hidden element for `selector`.
    pub fn attach(&mut self, selector: &str) {
        self.shown.insert(
            selector.to_string(),
            Shown {
                count: 1,
                visible: false,
                ..Shown::default()
            },
        );
    }

    /// Removes `selector`'s elements.
    pub fn remove(&mut self, selector: &str) {
        self.shown.remove(selector);
    }
}

/// The scripted page.
#[derive(Clone, Default)]
pub struct FakePage {
    /// Shared with every locator it makes.
    pub state: Rc<RefCell<State>>,
}

impl FakePage {
    /// A page showing each `(selector, text)`.
    pub fn showing(entries: &[(&str, &str)]) -> Self {
        let page = Self::default();
        for (selector, text) in entries {
            page.state.borrow_mut().show(selector, text);
        }
        page
    }

    /// Runs `step` after each click on `selector`.
    pub fn on_click(&self, selector: &str, step: impl Fn(&mut State) + 'static) {
        self.state
            .borrow_mut()
            .on_click
            .insert(selector.to_string(), Rc::new(step));
    }

    /// The calls so far.
    pub fn calls(&self) -> Vec<String> {
        self.state.borrow().calls.clone()
    }

    fn log(&self, call: String) {
        self.state.borrow_mut().calls.push(call);
    }
}

/// The elements a selector matches, or one of them.
#[derive(Clone)]
pub struct FakeFound {
    page: FakePage,
    selector: String,
    index: Option<usize>,
}

impl FakeFound {
    fn shown(&self) -> Shown {
        self.page
            .state
            .borrow()
            .shown
            .get(&self.selector)
            .cloned()
            .unwrap_or_default()
    }

    /// The element an action needs: one, or the indexed one.
    fn one(&self) -> Result<Shown, Error> {
        let shown = self.shown();
        match self.index {
            Some(index) if index < shown.count => Ok(shown),
            None if shown.count == 1 => Ok(shown),
            _ => Err(Error::new(format!(
                "{} matches {} elements",
                self.selector, shown.count
            ))),
        }
    }
}

impl Elements for FakeFound {
    fn count(&self) -> Result<usize, Error> {
        self.page.log(format!("count {}", self.selector));
        Ok(self.shown().count)
    }
    fn nth(&self, index: usize) -> Self {
        Self {
            index: Some(index),
            ..self.clone()
        }
    }
    fn first(&self) -> Self {
        self.nth(0)
    }
    fn is_visible(&self) -> Result<bool, Error> {
        self.page.log(format!("visible {}", self.selector));
        let shown = self.shown();
        let visible = self.index.unwrap_or(0) < shown.count && shown.visible;
        let (step, reads) = {
            let mut state = self.page.state.borrow_mut();
            let reads = state.reads.entry(self.selector.clone()).or_default();
            *reads += 1;
            let reads = *reads;
            (state.on_visible.get(&self.selector).cloned(), reads)
        };
        if let Some(step) = step {
            step(&mut self.page.state.borrow_mut(), reads);
        }
        Ok(visible)
    }
    fn inner_text(&self) -> Result<String, Error> {
        Ok(self.one()?.text)
    }
    fn fill(&self, value: &str) -> Result<(), Error> {
        self.one()?;
        self.page.log(format!("fill {}", self.selector));
        self.page
            .state
            .borrow_mut()
            .values
            .insert(self.selector.clone(), value.to_string());
        Ok(())
    }
    fn click(&self) -> Result<(), Error> {
        self.one()?;
        self.page.log(format!("click {}", self.selector));
        let step = self
            .page
            .state
            .borrow()
            .on_click
            .get(&self.selector)
            .cloned();
        if let Some(step) = step {
            step(&mut self.page.state.borrow_mut());
        }
        Ok(())
    }
    fn press_sequentially(&self, text: &str) -> Result<(), Error> {
        self.one()?;
        self.page.log(format!("type {}", self.selector));
        self.page
            .state
            .borrow_mut()
            .values
            .insert(self.selector.clone(), text.to_string());
        Ok(())
    }
    /// Fails as Playwright does when the wait times out.
    fn wait_visible(&self, _timeout: f64) -> Result<(), Error> {
        self.page.log(format!("wait {}", self.selector));
        let step = self
            .page
            .state
            .borrow()
            .on_wait_visible
            .get(&self.selector)
            .cloned();
        if let Some(step) = step {
            step(&mut self.page.state.borrow_mut());
        }
        if self.shown().visible {
            Ok(())
        } else {
            Err(Error::timeout(format!("{} is not visible", self.selector)))
        }
    }
    fn evaluate(&self, expression: &str) -> Result<Value, Error> {
        self.page.log(format!("evaluate {expression}"));
        Ok(json!(format!("element \"{}\"", self.selector)))
    }
    /// The selector `<these> >> <selector>`.
    fn locator(&self, selector: &str) -> Self {
        let scope = match self.index {
            Some(index) => format!("{} >> nth={index}", self.selector),
            None => self.selector.clone(),
        };
        Self {
            page: self.page.clone(),
            selector: format!("{scope} >> {selector}"),
            index: None,
        }
    }
    fn all(&self) -> Result<Vec<Self>, Error> {
        Ok((0..self.shown().count)
            .map(|index| self.nth(index))
            .collect())
    }
    fn all_inner_texts(&self) -> Result<Vec<String>, Error> {
        let shown = self.shown();
        Ok(vec![shown.text; shown.count])
    }
    fn get_attribute(&self, name: &str) -> Result<Option<String>, Error> {
        self.page.log(format!("attribute {} {name}", self.selector));
        Ok(self.one()?.attributes.get(name).cloned())
    }
    fn is_checked(&self) -> Result<bool, Error> {
        Ok(self.one()?.checked)
    }
    fn press(&self, key: &str) -> Result<(), Error> {
        self.one()?;
        self.page.log(format!("press {} {key}", self.selector));
        Ok(())
    }
}

impl Surface for FakePage {
    type Found = FakeFound;
    fn locator(&self, selector: &str) -> FakeFound {
        FakeFound {
            page: self.clone(),
            selector: selector.to_string(),
            index: None,
        }
    }
    /// The selector `<selector> >> has-text=<text>`.
    fn locator_has_text(&self, selector: &str, text: &str) -> FakeFound {
        self.locator(&format!("{selector} >> has-text={text}"))
    }
    fn press_key(&self, key: &str) -> Result<(), Error> {
        self.log(format!("key {key}"));
        Ok(())
    }
    /// The visible selectors, sorted.
    fn shown(&self, _selector: &str) -> String {
        let state = self.state.borrow();
        let mut visible: Vec<&String> = state
            .shown
            .iter()
            .filter(|(_, shown)| shown.visible)
            .map(|(selector, _)| selector)
            .collect();
        visible.sort();
        format!("visible {visible:?}")
    }
    fn wait_for_timeout(&self, _timeout: f64) -> Result<(), Error> {
        self.log("timeout".into());
        let step = self.state.borrow().on_wait.clone();
        if let Some(step) = step {
            step(&mut self.state.borrow_mut());
        }
        Ok(())
    }
    fn evaluate(&self, expression: &str) -> Result<Value, Error> {
        self.log(format!("evaluate {expression}"));
        Ok(json!("/tenant/x/event/y/election-chooser"))
    }
    fn monotonic(&self) -> f64 {
        let mut state = self.state.borrow_mut();
        let now = state.clock;
        state.clock += state.tick;
        now
    }
}
