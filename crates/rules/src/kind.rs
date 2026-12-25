//! What rules can set limits for.

macro_rules! kinds {
    ($($kind:ident $number:literal $name:literal,)*) => {
        /// What a constraint is about. The names in rule files are what [`Kind::name`] returns.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        #[repr(u8)]
        pub enum Kind {
            $($kind = $number,)*
        }

        impl Kind {
            pub const ALL: &[Kind] = &[$(Kind::$kind,)*];

            /// The word for it in rule files.
            pub fn name(self) -> &'static str {
                match self {
                    $(Kind::$kind => $name,)*
                }
            }
        }
    };
}

// The numbers are KiCad's.
kinds! {
    Clearance 1 "clearance",
    Creepage 2 "creepage",
    HoleClearance 3 "hole_clearance",
    HoleToHole 4 "hole_to_hole",
    EdgeClearance 5 "edge_clearance",
    HoleSize 6 "hole_size",
    CourtyardClearance 7 "courtyard_clearance",
    SilkClearance 8 "silk_clearance",
    TextHeight 9 "text_height",
    LineWidth 10 "line_width",
    TrackWidth 11 "track_width",
    TrackSegmentLength 12 "track_segment_length",
    AnnularWidth 13 "annular_width",
    ZoneConnection 14 "zone_connection",
    ThermalGap 15 "thermal_relief_gap",
    ThermalSpokeWidth 16 "thermal_spoke_width",
    MinResolvedSpokes 17 "min_resolved_spokes",
    MaskExpansion 18 "solder_mask_expansion",
    PasteMargin 19 "solder_paste_abs_margin",
    PasteRatio 20 "solder_paste_rel_margin",
    Disallow 21 "disallow",
    ViaDiameter 22 "via_diameter",
    Length 23 "length",
    NetChainLength 24 "net_chain_length",
    StubLength 25 "stub_length",
    ReturnPath 26 "return_path",
    Skew 27 "skew",
    PairGap 28 "diff_pair_gap",
    MaxUncoupled 29 "diff_pair_uncoupled",
    ViaCount 31 "via_count",
    PhysicalClearance 32 "physical_clearance",
    PhysicalHoleClearance 33 "physical_hole_clearance",
    Assertion 34 "assertion",
    ConnectionWidth 35 "connection_width",
    TrackAngle 36 "track_angle",
    ViaDangling 37 "via_dangling",
    BridgedMask 38 "bridged_mask",
    MaskSliver 39 "solder_mask_sliver",
    MicroviaStackDepth 40 "microvia_stack_depth",
    HoleAspectRatio 41 "hole_aspect_ratio",
}

impl Kind {
    /// Finds a kind by its name in rule files, old names included.
    pub fn from_name(name: &str) -> Option<Kind> {
        let name = match name {
            "hole" => "hole_size",
            "mechanical_clearance" => "physical_clearance",
            "mechanical_hole_clearance" => "physical_hole_clearance",
            "text_thickness" => "line_width",
            name => name,
        };
        Kind::ALL.iter().copied().find(|k| k.name() == name)
    }

    /// Whether it is about one item, so that conditions cannot name a second one.
    pub fn is_unary(self) -> bool {
        matches!(
            self,
            Kind::HoleSize
                | Kind::TextHeight
                | Kind::LineWidth
                | Kind::TrackSegmentLength
                | Kind::AnnularWidth
                | Kind::MaskExpansion
                | Kind::PasteMargin
                | Kind::PasteRatio
                | Kind::Disallow
                | Kind::ViaDiameter
                | Kind::Length
                | Kind::NetChainLength
                | Kind::StubLength
                | Kind::ReturnPath
                | Kind::Skew
                | Kind::ViaCount
                | Kind::Assertion
                | Kind::ViaDangling
                | Kind::BridgedMask
                | Kind::MicroviaStackDepth
                | Kind::HoleAspectRatio
        )
    }

    /// Whether it asks for a distance, which cannot be more than half a metre.
    pub fn is_distance(self) -> bool {
        matches!(
            self,
            Kind::Clearance
                | Kind::HoleClearance
                | Kind::EdgeClearance
                | Kind::CourtyardClearance
                | Kind::SilkClearance
                | Kind::PhysicalClearance
                | Kind::PhysicalHoleClearance
        )
    }
}
