//! The functions that rule conditions can call.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Function {
    ExistsOnLayer,
    IsPlated,
    IntersectsCourtyard,
    IntersectsFrontCourtyard,
    IntersectsBackCourtyard,
    IntersectsArea,
    IntersectsKeepout,
    EnclosedByArea,
    IsMicroVia,
    IsBlindVia,
    IsBuriedVia,
    IsBlindBuriedVia,
    IsStackedVia,
    MemberOfGroup,
    MemberOfFootprint,
    MemberOfSheet,
    MemberOfSheetOrChildren,
    FromTo,
    IsCoupledDiffPair,
    InDiffPair,
    InNetChain,
    HasNetChain,
    InNetChainClass,
    GetField,
    HasNetclass,
    HasExactNetclass,
    HasComponentClass,
    CustomProperty,
    HasCustomProperty,
}

use Function::*;

const NAMES: &[(&str, Function)] = &[
    ("existsOnLayer", ExistsOnLayer),
    ("isPlated", IsPlated),
    ("insideCourtyard", IntersectsCourtyard),
    ("insideFrontCourtyard", IntersectsFrontCourtyard),
    ("insideBackCourtyard", IntersectsBackCourtyard),
    ("intersectsCourtyard", IntersectsCourtyard),
    ("intersectsFrontCourtyard", IntersectsFrontCourtyard),
    ("intersectsBackCourtyard", IntersectsBackCourtyard),
    ("insideArea", IntersectsKeepout),
    ("intersectsArea", IntersectsArea),
    ("intersectsKeepout", IntersectsKeepout),
    ("enclosedByArea", EnclosedByArea),
    ("isMicroVia", IsMicroVia),
    ("isBlindVia", IsBlindVia),
    ("isBuriedVia", IsBuriedVia),
    ("isBlindBuriedVia", IsBlindBuriedVia),
    ("isStackedVia", IsStackedVia),
    ("memberOf", MemberOfGroup),
    ("memberOfGroup", MemberOfGroup),
    ("memberOfFootprint", MemberOfFootprint),
    ("memberOfSheet", MemberOfSheet),
    ("memberOfSheetOrChildren", MemberOfSheetOrChildren),
    ("fromTo", FromTo),
    ("isCoupledDiffPair", IsCoupledDiffPair),
    ("inDiffPair", InDiffPair),
    ("inNetChain", InNetChain),
    ("hasNetChain", HasNetChain),
    ("inNetChainClass", InNetChainClass),
    ("getField", GetField),
    ("hasNetclass", HasNetclass),
    ("hasExactNetclass", HasExactNetclass),
    ("hasComponentClass", HasComponentClass),
    ("customProperty", CustomProperty),
    ("hasCustomProperty", HasCustomProperty),
];

impl Function {
    pub fn from_name(name: &str) -> Option<Function> {
        NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, f)| *f)
    }

    pub fn argument_count(self) -> usize {
        match self {
            IsPlated | IsMicroVia | IsBlindVia | IsBuriedVia | IsBlindBuriedVia | IsStackedVia
            | IsCoupledDiffPair | HasNetChain => 0,
            FromTo => 2,
            _ => 1,
        }
    }

    /// Whether an empty name is a mistake in the rule.
    pub(crate) fn needs_argument(self) -> bool {
        self.argument_count() > 0
            && !matches!(self, ExistsOnLayer | FromTo | CustomProperty | HasCustomProperty)
    }

    /// Whether the answer is the same for all items of a net.
    pub fn is_about_nets(self) -> bool {
        matches!(self, HasNetclass | HasExactNetclass | InDiffPair | InNetChain | HasNetChain | InNetChainClass)
    }

    /// Whether the answer depends on outlines, which [`crate::Shapes`] knows.
    pub fn needs_shapes(self) -> bool {
        matches!(
            self,
            IntersectsCourtyard | IntersectsFrontCourtyard | IntersectsBackCourtyard | IntersectsArea
                | IntersectsKeepout | EnclosedByArea | IsStackedVia | FromTo
        )
    }
}
