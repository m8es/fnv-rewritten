//! What containers and actors hold.
//!
//! A holder is a placed reference whose base object is a container, an
//! NPC or a creature. Its inventory starts as the base record's item list
//! (`CNTO`) and is read the first time something asks for it.
//!
//! Rules kept from the original:
//!
//! * `GetItemCount` is 0 for a reference that is not a holder. Given a
//!   form list it adds up the counts of the listed items.
//! * `AddItem` given a form list adds the count of every listed item. A
//!   count of 0 adds nothing.
//! * `RemoveItem` removes at most what the holder has; given a form list
//!   it removes up to the count of every listed item.
//!
//! Form lists can grow while the game runs: `AddFormToFormList` puts a
//! form at the head of a list unless the list already has it. `IsInList`
//! asks whether a reference's base object is in a list.
//!
//! Not handled yet: leveled items (as an `AddItem` argument, where the
//! command is counted as unimplemented, and as base-record entries, which
//! stay unrolled under the list's own ID), actors that take their
//! inventory from a template, negative `AddItem` counts, item condition
//! and equipping.

use crate::Game;
use fnv_esm::{GlobalFormId, RecordType};
use fnv_records::{containers, FormList};
use std::collections::HashMap;

/// What an item argument stands for.
pub enum Items {
    /// A single object (or a form the load order does not have).
    One(GlobalFormId),
    /// The entries of a form list.
    List(Vec<GlobalFormId>),
    /// A leveled item list, which has to be rolled.
    Leveled,
}

impl Game<'_> {
    /// Resolve an item argument: itself, a form list's entries, or a
    /// leveled list.
    pub fn items(&self, item: GlobalFormId) -> Items {
        match self.lo.get(item) {
            Ok(Some((owner, rec))) => match rec.record_type() {
                RecordType::Flst => Items::List(
                    self.form_lists
                        .get(&item)
                        .cloned()
                        .or_else(|| FormList::parse(&rec, owner).ok().map(|l| l.forms))
                        .unwrap_or_default(),
                ),
                RecordType::Lvli => Items::Leveled,
                _ => Items::One(item),
            },
            _ => Items::One(item),
        }
    }

    /// The entries of form list `list` as they are now, read from its
    /// record on first use. `None` if `list` is not a form list.
    pub fn form_list(&mut self, list: GlobalFormId) -> Option<&mut Vec<GlobalFormId>> {
        if !self.form_lists.contains_key(&list) {
            let (owner, rec) = self.lo.get(list).ok()??;
            if rec.record_type() != RecordType::Flst {
                return None;
            }
            // A list that does not parse starts empty.
            let forms = FormList::parse(&rec, owner).map(|l| l.forms);
            self.form_lists.insert(list, forms.unwrap_or_default());
        }
        self.form_lists.get_mut(&list)
    }

    /// `AddFormToFormList`: put `form` at the head of the list unless it
    /// is already in it. False if `list` is not a form list.
    pub fn add_to_form_list(&mut self, list: GlobalFormId, form: GlobalFormId) -> bool {
        let Some(forms) = self.form_list(list) else {
            return false;
        };
        if !forms.contains(&form) {
            forms.insert(0, form);
        }
        true
    }

    /// The inventory of `holder`, read from its base record on first use.
    /// `None` if it is not a reference to a container or actor.
    fn inventory(&mut self, holder: GlobalFormId) -> Option<&mut HashMap<GlobalFormId, i32>> {
        if !self.inventories.contains_key(&holder) {
            let base = self.reference(holder)?.base?;
            let (owner, rec) = self.lo.get(base).ok()??;
            if !matches!(
                rec.record_type(),
                RecordType::Cont | RecordType::Npc | RecordType::Crea
            ) {
                return None;
            }
            let mut items = HashMap::new();
            // A base record whose list does not parse holds nothing.
            for (item, count) in containers::contents(&rec, owner).unwrap_or_default() {
                *items.entry(item).or_insert(0) += count;
            }
            self.inventories.insert(holder, items);
        }
        self.inventories.get_mut(&holder)
    }

    /// How many of `item` (one object, not a list) `holder` has. `None`
    /// if `holder` is not a container or actor.
    pub fn item_count(&mut self, holder: GlobalFormId, item: GlobalFormId) -> Option<i32> {
        Some(self.inventory(holder)?.get(&item).copied().unwrap_or(0))
    }

    /// Give `holder` `count` more of `item`. False if `holder` is not a
    /// container or actor.
    pub fn add_item(&mut self, holder: GlobalFormId, item: GlobalFormId, count: i32) -> bool {
        let Some(inventory) = self.inventory(holder) else {
            return false;
        };
        if count > 0 {
            let held = inventory.entry(item).or_insert(0);
            *held = held.saturating_add(count);
        }
        true
    }

    /// Take up to `count` of `item` from `holder`; returns how many were
    /// taken.
    pub fn remove_item(&mut self, holder: GlobalFormId, item: GlobalFormId, count: i32) -> i32 {
        let Some(held) = self.inventory(holder).and_then(|i| i.get_mut(&item)) else {
            return 0;
        };
        let taken = count.min(*held).max(0);
        *held -= taken;
        taken
    }
}
