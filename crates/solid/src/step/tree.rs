//! Which solids a STEP file shows, and where. Assemblies show a solid several times.

use super::file::{Entity, File, Value};
use super::placement::{HERE, Placement, Units};
use std::collections::HashMap;

/// No sensible assembly has more parts, but a small damaged file can ask for billions.
const MOST: usize = 50_000;
const DEEPEST: u32 = 40;

/// Something with faces: a solid, or a set of open surfaces.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shown {
    pub item: u64,
    /// Where the units are.
    pub context: Option<u64>,
    pub place: Placement,
    /// Things around it that may have a colour, from the outside in.
    pub around: Option<u64>,
}

struct Shapes {
    items: Vec<u64>,
    context: Option<u64>,
    inside: Vec<(u64, Placement)>,
    is_inside: bool,
}

pub fn shown(file: &File) -> Vec<Shown> {
    let mut all: HashMap<u64, Shapes> = HashMap::new();
    let mut order = Vec::new();
    let is_shapes = |n: &str| {
        n.ends_with("SHAPE_REPRESENTATION") && n != "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION"
    };
    for (id, e) in file.find(is_shapes) {
        let named = e.get("REPRESENTATION").filter(|v| v.len() >= 2);
        let v = named.unwrap_or(e.values());
        let items = v.get(1).map_or(Vec::new(), |l| l.ids().collect());
        let context = v.get(2).and_then(Value::id);
        all.insert(id, Shapes { items, context, inside: Vec::new(), is_inside: false });
        order.push(id);
    }
    link(file, &mut all);

    let mut tree = Tree { file, all: &all, out: Vec::new() };
    let mut tops: Vec<u64> = order.iter().copied().filter(|id| !all[id].is_inside).collect();
    if tops.is_empty() {
        tops = order;
    }
    for id in tops {
        tree.visit(id, HERE, None, 0);
    }
    if tree.out.is_empty() {
        // Solids that nothing refers to.
        for (item, _) in file.find(is_solid) {
            tree.out.push(Shown { item, context: None, place: HERE, around: None });
        }
    }
    tree.out
}

fn is_solid(name: &str) -> bool {
    matches!(
        name,
        "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" | "FACETED_BREP" | "SHELL_BASED_SURFACE_MODEL"
    )
}

/// Finds which shapes contain which.
fn link(file: &File, all: &mut HashMap<u64, Shapes>) {
    // From a product to its shapes. Steps in between are called "property of the shape".
    let property: HashMap<u64, u64> = file
        .find(|n| n == "PRODUCT_DEFINITION_SHAPE")
        .iter()
        .filter_map(|(id, e)| Some((*id, e.values().get(2)?.id()?)))
        .collect();
    let product: HashMap<u64, u64> = file
        .find(|n| n == "SHAPE_DEFINITION_REPRESENTATION")
        .iter()
        .filter_map(|(_, e)| {
            let v = e.values();
            Some((v.get(1)?.id()?, *property.get(&v.first()?.id()?)?))
        })
        .collect();
    let usage: HashMap<u64, (u64, u64)> = file
        .find(|n| n == "NEXT_ASSEMBLY_USAGE_OCCURRENCE")
        .iter()
        .filter_map(|(id, e)| Some((*id, (e.values().get(3)?.id()?, e.values().get(4)?.id()?))))
        .collect();
    // The product that contains, and the one inside, by the relationship between their shapes.
    let mut roles: HashMap<u64, (u64, u64)> = HashMap::new();
    for (_, e) in file.find(|n| n == "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION") {
        let v = e.values();
        let ids = v.first().and_then(Value::id).zip(v.get(1).and_then(Value::id));
        let pair = ids.and_then(|(r, p)| Some((r, *usage.get(property.get(&p)?)?)));
        roles.extend(pair);
    }

    for (id, e) in file.find(|n| n.ends_with("REPRESENTATION_RELATIONSHIP")) {
        let v = e.get("REPRESENTATION_RELATIONSHIP").unwrap_or(e.values());
        let Some((a, b)) = v.get(2).and_then(Value::id).zip(v.get(3).and_then(Value::id)) else {
            continue;
        };
        if a == b || !all.contains_key(&a) || !all.contains_key(&b) {
            continue;
        }
        let moved = e.get("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION");
        let moved = moved.map(|v| v.first().and_then(Value::id));
        let (outer, inner, place) = match moved {
            Some(transformation) => {
                // The first of the pair is the inner one, unless the products say otherwise.
                let is_turned = roles.get(&id).is_some_and(|(outer, inner)| {
                    product.get(&a) == Some(outer) && product.get(&b) == Some(inner)
                });
                let (outer, inner) = if is_turned { (a, b) } else { (b, a) };
                let place = transformation.and_then(|t| between(file, t, outer, inner, all));
                (outer, inner, place.unwrap_or(HERE))
            }
            // Two names for the same: the one with solids is inside.
            None if has_solids(file, &all[&a]) && !has_solids(file, &all[&b]) => (b, a, HERE),
            None => (a, b, HERE),
        };
        if let Some(s) = all.get_mut(&outer) {
            s.inside.push((inner, place));
        }
        if let Some(s) = all.get_mut(&inner) {
            s.is_inside = true;
        }
    }

    // Shapes that show others as one of their items.
    for id in all.keys().copied().collect::<Vec<_>>() {
        for item in all[&id].items.clone() {
            if let Some((source, _)) = file.entity(item).and_then(|e| mapped(file, &e))
                && let Some(s) = all.get_mut(&source)
            {
                s.is_inside = true;
            }
        }
    }
}

fn has_solids(file: &File, shapes: &Shapes) -> bool {
    shapes.items.iter().any(|i| {
        file.entity(*i).is_some_and(|e| e.names().any(|n| is_solid(n) || n == "MAPPED_ITEM"))
    })
}

/// Reads an `ITEM_DEFINED_TRANSFORMATION`, which names two places, one in each of the shapes.
fn between(
    file: &File,
    id: u64,
    outer: u64,
    inner: u64,
    all: &HashMap<u64, Shapes>,
) -> Option<Placement> {
    let e = file.entity(id)?;
    let v = e.values();
    let (mut from, mut to) = (v.get(2)?.id()?, v.get(3)?.id()?);
    let (outer, inner) = (all.get(&outer)?, all.get(&inner)?);
    let is_turned =
        !inner.items.contains(&from) && (inner.items.contains(&to) || outer.items.contains(&from));
    if is_turned {
        (from, to) = (to, from);
    }
    let from = Placement::read(file, from, &Units::read(file, inner.context))?;
    let to = Placement::read(file, to, &Units::read(file, outer.context))?;
    Some(Placement::between(&from, &to))
}

/// The shapes that a `MAPPED_ITEM` shows, and what they are measured from.
fn mapped(file: &File, e: &Entity) -> Option<(u64, u64)> {
    let v = e.get("MAPPED_ITEM")?;
    let map = file.entity(v.get(v.len().checked_sub(2)?)?.id()?)?;
    let v = map.get("REPRESENTATION_MAP")?;
    Some((v.get(1)?.id()?, v.first()?.id()?))
}

struct Tree<'a> {
    file: &'a File<'a>,
    all: &'a HashMap<u64, Shapes>,
    out: Vec<Shown>,
}

impl Tree<'_> {
    fn visit(&mut self, id: u64, place: Placement, around: Option<u64>, depth: u32) {
        let Some(shapes) = self.all.get(&id).filter(|_| depth < DEEPEST) else { return };
        for &item in &shapes.items {
            if self.out.len() >= MOST {
                return;
            }
            let Some(e) = self.file.entity(item) else { continue };
            if e.names().any(is_solid) {
                self.out.push(Shown { item, context: shapes.context, place, around });
            } else if let Some((source, origin)) = mapped(self.file, &e) {
                let target = e.get("MAPPED_ITEM").and_then(|v| v.last()?.id());
                let units = Units::read(self.file, shapes.context);
                let inner = self.all.get(&source).and_then(|s| s.context);
                let from = Placement::read(self.file, origin, &Units::read(self.file, inner));
                let to = target.and_then(|t| Placement::read(self.file, t, &units));
                let way = from.zip(to).map_or(HERE, |(f, t)| Placement::between(&f, &t));
                self.visit(source, place.after(&way), Some(item), depth + 1);
            }
        }
        for (inner, way) in &shapes.inside {
            self.visit(*inner, place.after(way), around, depth + 1);
        }
    }
}
