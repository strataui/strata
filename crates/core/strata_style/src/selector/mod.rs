//! CSS Selector parser, specificity calculator, and hierarchical element matcher.
//!
//! Implements W3C Selectors Level 3 & Level 4:
//! - Compound selectors (Universal, Type, ID, Class, Attribute, Pseudo-class)
//! - Combinators: Descendant (` `), Child (`>`), Adjacent Sibling (`+`), Subsequent Sibling (`~`)
//! - Attribute matching operators: `[attr]`, `[attr=val]`, `[attr^=val]`, `[attr$=val]`, `[attr*=val]`, `[attr~=val]`, `[attr|=val]`
//! - W3C 4-tuple specificity calculation `(inline, id, class/attr/pseudo, type)`

use crate::specificity::Specificity;

/// Interactive element pseudo-classes and environmental state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PseudoState {
    pub is_hovered: bool,
    pub is_focused: bool,
    pub is_active: bool,
    pub is_disabled: bool,
    pub is_dark: bool,
    pub is_group_hovered: bool,
    pub is_group_focused: bool,
    pub is_group_active: bool,
}

/// Attribute matching operator per W3C CSS Selectors Level 4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeMatchOp {
    /// `[attr]` - Element has attribute regardless of value.
    Exists,
    /// `[attr=val]` - Element attribute equals exact value.
    Exact(String),
    /// `[attr^=val]` - Element attribute value begins with prefix.
    Prefix(String),
    /// `[attr$=val]` - Element attribute value ends with suffix.
    Suffix(String),
    /// `[attr*=val]` - Element attribute value contains substring.
    Substring(String),
    /// `[attr~=val]` - Element attribute value is a whitespace-separated list containing word.
    Includes(String),
    /// `[attr|=val]` - Element attribute value is exactly val or starts with val followed by '-'.
    DashMatch(String),
}

/// Parsed attribute selector declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeSelector {
    pub name: String,
    pub op: AttributeMatchOp,
}

impl AttributeSelector {
    /// Evaluates whether this attribute selector matches a list of key-value attributes.
    pub fn matches(&self, attributes: &[(String, String)]) -> bool {
        for (k, v) in attributes {
            if k.eq_ignore_ascii_case(&self.name) {
                return match &self.op {
                    AttributeMatchOp::Exists => true,
                    AttributeMatchOp::Exact(expected) => v == expected,
                    AttributeMatchOp::Prefix(prefix) => v.starts_with(prefix),
                    AttributeMatchOp::Suffix(suffix) => v.ends_with(suffix),
                    AttributeMatchOp::Substring(sub) => v.contains(sub),
                    AttributeMatchOp::Includes(word) => v.split_whitespace().any(|w| w == word),
                    AttributeMatchOp::DashMatch(prefix) => {
                        v == prefix || v.starts_with(&format!("{}-", prefix))
                    }
                };
            }
        }
        false
    }
}

/// Atomic part of a CSS compound selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectorPart {
    Universal,
    Tag(String),
    Id(String),
    Class(String),
    Attribute(AttributeSelector),
    PseudoClass(String),
}

/// Combinator relating two compound selectors in a complex selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    /// `E F` - Element F is an arbitrary descendant of element E.
    Descendant,
    /// `E > F` - Element F is an immediate child of element E.
    Child,
    /// `E + F` - Element F is immediately preceded by sibling element E.
    AdjacentSibling,
    /// `E ~ F` - Element F is preceded by sibling element E.
    SubsequentSibling,
}

/// A compound selector representing a sequence of simple selectors without combinators.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompoundSelector {
    pub parts: Vec<SelectorPart>,
    pub specificity: Specificity,
}


mod matching;
mod parse;

pub use matching::matches_an_plus_b;
pub use parse::{compute_subselector_specificity, split_selector_list};

/// Light-weight reference to a DOM element for hierarchical selector matching.
#[derive(Debug, Clone, Copy)]
pub struct ElementRef<'a> {
    pub tag: &'a str,
    pub classes: &'a [String],
    pub id: Option<&'a str>,
    pub attributes: &'a [(String, String)],
    pub children: &'a [ElementRef<'a>],
}

impl<'a> ElementRef<'a> {
    /// Constructs a basic ElementRef with no children.
    pub const fn new(
        tag: &'a str,
        classes: &'a [String],
        id: Option<&'a str>,
        attributes: &'a [(String, String)],
    ) -> Self {
        Self {
            tag,
            classes,
            id,
            attributes,
            children: &[],
        }
    }

    /// Attaches child ElementRefs for :has() and structural evaluation.
    pub const fn with_children(mut self, children: &'a [ElementRef<'a>]) -> Self {
        self.children = children;
        self
    }
}

/// Parsed CSS selector with support for combinators and W3C specificity calculation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    pub raw: String,
    /// Target compound selector (rightmost subject in CSS rule).
    pub target: CompoundSelector,
    /// Combinator steps from right to left (Combinator preceding the target, CompoundSelector of that element).
    pub steps: Vec<(Combinator, CompoundSelector)>,
    /// Simple parts of the target compound selector for backward compatibility.
    pub parts: Vec<SelectorPart>,
    /// Total W3C specificity for the entire selector chain.
    pub specificity: Specificity,
}
