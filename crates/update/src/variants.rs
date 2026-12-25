//! Brings over what is different in the variants of a design.
//!
//! A component for which a variant names another footprint gets that one beside its own, with the
//! same reference. In each variant all of them but one are marked as "do not populate".

use crate::parts;
use crate::report::{NoteKind, What};
use crate::run::{Run, is_same};
use ecad_board::{EditError, Setting, Vary};
use ecad_schematic::{Component, ComponentVariant, Variant};
use ecad_sexpr::NodeId;

fn footprint(v: &ComponentVariant) -> Option<&str> {
    let field = v.fields.iter().find(|(name, _)| name == "Footprint");
    field.map(|(_, value)| value.as_str()).filter(|f| !f.is_empty())
}

/// The footprints that variants name in the place of the usual one.
pub fn other_footprints(c: &Component) -> Vec<&str> {
    let mut all: Vec<&str> = Vec::new();
    for name in c.variants.iter().filter_map(footprint) {
        let known = |other: &str| is_same(name, other) || is_same(other, name);
        if !known(&c.footprint) && !all.iter().any(|o| known(o)) {
            all.push(name);
        }
    }
    all
}

/// The component as its footprint of this name shows it: like in the first variant that wants it,
/// but not populated, because the design as such does not want it.
pub fn stand_in(c: &Component, name: &str) -> Component {
    let mut c = c.clone();
    let first = c.variants.iter().find(|v| footprint(v).is_some_and(|f| is_same(f, name)));
    for (field, value) in first.map(|v| v.fields.clone()).unwrap_or_default() {
        if field == "Value" {
            c.value.clone_from(&value);
        } else if let Some((_, old)) = c.fields.iter_mut().find(|(n, _)| *n == field) {
            *old = value;
        }
    }
    c.footprint = name.to_owned();
    c.dnp = true;
    c
}

impl Run<'_, '_> {
    /// Makes the board list the variants of the design.
    pub fn list_variants(&mut self, variants: &[Variant]) -> Result<(), EditError> {
        let old = self.e.board().listed_variants().to_vec();
        if old == variants {
            return Ok(());
        }
        if !variants.is_empty() && !self.e.can_vary() {
            self.report.notes.push(crate::Note {
                component: None,
                node: None,
                reference: String::new(),
                kind: NoteKind::NoVariants,
            });
            return Ok(());
        }
        self.e.list_variants(variants)?;
        let mut tell = |what| {
            let (component, node, reference) = (None, None, String::new());
            self.report.changes.push(crate::Change { component, node, reference, what });
        };
        for v in variants.iter().filter(|v| !old.contains(v)) {
            tell(What::Variant { name: v.name.clone() });
        }
        for v in old.iter().filter(|o| !variants.iter().any(|v| v.name == o.name)) {
            tell(What::VariantGone { name: v.name.clone() });
        }
        Ok(())
    }

    /// Writes what is different about one footprint of a component. `name` is the footprint that
    /// it stands for, and `several` tells whether there are others beside it.
    pub fn vary(
        &mut self,
        node: NodeId,
        c: &Component,
        name: &str,
        several: bool,
    ) -> Result<(), EditError> {
        if !self.options.update_fields || !self.e.can_vary() {
            return Ok(());
        }
        let first = self.report.changes.len();
        let r = c.reference.as_str();
        let doc = &self.e.board().doc;
        let old = ecad_board::differences(doc, node);
        let usual = parts::fields(doc, node);
        let usual = |field: &str| {
            let found = usual.iter().find(|(_, n, _)| n == field);
            found.map_or("", |(.., text)| text.as_str())
        };
        let mut done = Vec::new();
        for v in &c.variants {
            let wanted = footprint(v).unwrap_or(&c.footprint);
            let is_chosen = is_same(wanted, name) || is_same(name, wanted);
            if !is_chosen && !several {
                continue;
            }
            done.push(v.name.to_lowercase());
            let had = old.iter().find(|d| d.variant.to_lowercase() == v.name.to_lowercase());
            let dnp = !is_chosen || v.dnp.unwrap_or(c.dnp);
            let settings = [
                (Setting::Fitted, "dnp", "do not populate", dnp, had.and_then(|d| d.dnp)),
                (
                    Setting::InPartsList,
                    "exclude_from_bom",
                    "left out of the parts list",
                    !v.in_bom.unwrap_or(c.in_bom),
                    had.and_then(|d| d.in_bom).map(|on| !on),
                ),
                (
                    Setting::InSimulation,
                    "exclude_from_sim",
                    "left out of simulations",
                    !v.in_simulation.unwrap_or(c.in_simulation),
                    had.and_then(|d| d.in_simulation).map(|on| !on),
                ),
                (
                    Setting::InPositionFiles,
                    "exclude_from_pos_files",
                    "left out of position files",
                    !v.in_position_files.unwrap_or(c.in_position_files),
                    had.and_then(|d| d.in_position_files).map(|on| !on),
                ),
            ];
            for (setting, word, about, out, stored) in settings {
                if !self.e.can_hold(word) {
                    continue;
                }
                let base = parts::has_attribute(&self.e.board().doc, node, word);
                if stored.unwrap_or(base) == out {
                    continue;
                }
                self.e.vary(node, &v.name, Vary::Setting(setting, Some(!out)))?;
                let variant = v.name.clone();
                self.change(node, r, What::VariantAttribute { variant, name: about, on: out });
            }

            // The footprint may have the texts of another variant.
            let mut fields = v.fields.clone();
            let own = c.fields.iter().cloned().chain([("Value".to_owned(), c.value.clone())]);
            if is_chosen && name != c.footprint {
                fields.extend(own.filter(|(n, _)| !v.fields.iter().any(|(o, _)| o == n)));
            }
            fields.retain(|(n, _)| n != "Footprint" && n != "Reference" && n != "Component Class");
            let had = had.map_or(&[][..], |d| &d.fields);
            for (field, to) in &fields {
                let stored = had.iter().find(|(n, _)| n == field).map(|(_, text)| text.as_str());
                if stored.unwrap_or(usual(field)) == to {
                    continue;
                }
                let new = Some(to.as_str()).filter(|to| *to != usual(field));
                self.e.vary(node, &v.name, Vary::Field(field, new))?;
                self.tell_field(node, r, &v.name, field, to);
            }
            for (field, text) in had.iter().filter(|(n, _)| !fields.iter().any(|(o, _)| o == n)) {
                self.e.vary(node, &v.name, Vary::Field(field, None))?;
                if text != usual(field) {
                    self.tell_field(node, r, &v.name, field, usual(field));
                }
            }
        }
        for d in old.iter().filter(|d| !done.contains(&d.variant.to_lowercase())) {
            self.e.vary(node, &d.variant, Vary::Same)?;
            self.change(node, r, What::VariantSame { variant: d.variant.clone() });
        }
        if self.is_new(node) {
            self.report.changes.truncate(first);
        }
        Ok(())
    }

    fn tell_field(&mut self, node: NodeId, r: &str, variant: &str, name: &str, to: &str) {
        let (variant, name, to) = (variant.to_owned(), name.to_owned(), to.to_owned());
        self.change(node, r, What::VariantField { variant, name, to });
    }
}
