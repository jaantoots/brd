//! What was done, and how to take it back.

use brd_model::*;

use crate::api::{self, ApiError, Result};
use crate::icons::Icon;

/// What was done or refused: on what, a sign, and the value as it is. No sentence is made of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub on: String,
    /// With what it says to a screen reader.
    pub sign: Option<(Icon, &'static str)>,
    pub text: String,
}

impl Note {
    pub fn new(icon: Icon, says: &'static str, text: impl Into<String>) -> Self {
        Self {
            on: String::new(),
            sign: Some((icon, says)),
            text: text.into(),
        }
    }
    /// One of brd's own few words.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }
    pub fn on(self, on: String) -> Self {
        Self { on, ..self }
    }
    pub fn read_out(&self) -> String {
        let says = self.sign.map_or("", |(_, s)| s);
        [&self.on, says, &self.text].join(" ").trim().into()
    }
}

#[derive(Debug, Clone)]
pub struct Done {
    pub item: i64,
    pub note: Note,
    pub back: Back,
}

#[derive(Debug, Clone)]
pub enum Back {
    Ops(Vec<i64>),
    /// Stated in a doc too, which the op alone would not put back.
    Priority(Priority),
    Mark(Option<String>),
    Patch(ItemPatch),
    Link(i64),
    /// It can't be, for this reason.
    No(&'static str),
}

impl Back {
    pub fn ops(ops: impl IntoIterator<Item = Op>) -> Self {
        Self::Ops(ops.into_iter().map(|o| o.id).collect())
    }
    pub fn possible(&self) -> bool {
        !matches!(self, Self::No(_))
    }
    pub fn deletes(&self) -> bool {
        matches!(self, Self::Patch(p) if p.deleted == Some(true))
    }
}

pub async fn undo(d: &Done) -> Result<()> {
    match &d.back {
        Back::Ops(ids) => {
            // One that can't be doesn't keep the rest from it.
            let mut refused = None;
            for id in ids.iter().rev() {
                refused = api::op(*id, "undo").await.err().or(refused);
            }
            return refused.map_or(Ok(()), Err);
        }
        Back::Priority(p) => _ = api::priority(d.item, *p).await?,
        Back::Mark(at) => _ = api::unack(d.item, at.clone()).await?,
        Back::Patch(p) => _ = api::patch(d.item, p).await?,
        Back::Link(id) => _ = api::unlink(*id).await?,
        Back::No(why) => return Err(ApiError((*why).into())),
    }
    Ok(())
}
