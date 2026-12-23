//! What was done, and how to take it back.

use brd_model::*;

use crate::api::{self, ApiError, Result};

#[derive(Debug, Clone)]
pub struct Done {
    pub item: i64,
    pub words: String,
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
            for id in ids.iter().rev() {
                api::op(*id, "undo").await?;
            }
        }
        Back::Priority(p) => _ = api::priority(d.item, *p).await?,
        Back::Mark(at) => _ = api::unack(d.item, at.clone()).await?,
        Back::Patch(p) => _ = api::patch(d.item, p).await?,
        Back::Link(id) => _ = api::unlink(*id).await?,
        Back::No(why) => return Err(ApiError((*why).into())),
    }
    Ok(())
}
