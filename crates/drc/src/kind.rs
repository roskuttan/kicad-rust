//! The kinds of findings, with the names that KiCad has for them in projects and reports. How bad
//! each is follows from [`ecad_rules::Settings::severity`].

macro_rules! kinds {
    ($($name:ident, $key:literal, $title:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Kind {
            $($name,)*
        }

        impl Kind {
            pub const ALL: &[Kind] = &[$(Kind::$name,)*];

            /// The name in project files and reports.
            pub fn key(self) -> &'static str {
                match self {
                    $(Kind::$name => $key,)*
                }
            }

            pub fn title(self) -> &'static str {
                match self {
                    $(Kind::$name => $title,)*
                }
            }

            pub fn parse(key: &str) -> Option<Kind> {
                Kind::ALL.iter().copied().find(|k| k.key() == key)
            }
        }
    };
}

kinds! {
    UnconnectedItems, "unconnected_items", "Missing connection between items";
    ShortingItems, "shorting_items", "Items shorting two nets";
    ItemsNotAllowed, "items_not_allowed", "Items not allowed";
    TextOnEdgeCuts, "text_on_edge_cuts", "Text or graphic on Edge.Cuts layer";
    Clearance, "clearance", "Clearance violation";
    Creepage, "creepage", "Creepage violation";
    TracksCrossing, "tracks_crossing", "Tracks crossing";
    CopperEdgeClearance, "copper_edge_clearance", "Board edge clearance violation";
    IsolatedCopper, "isolated_copper", "Isolated copper fill";
    StarvedThermal, "starved_thermal", "Thermal relief connection to zone incomplete";
    ViaDangling, "via_dangling", "Via is not connected or connected on only one layer";
    TrackDangling, "track_dangling", "Track has unconnected end";
    HoleToHole, "hole_to_hole", "Drilled hole too close to other hole";
    HolesCoLocated, "holes_co_located", "Drilled holes co-located";
    HoleClearance, "hole_clearance", "Hole clearance violation";
    TrackWidth, "track_width", "Track width";
    TrackAngle, "track_angle", "Track angle";
    TrackSegmentLength, "track_segment_length", "Track segment length";
    AnnularWidth, "annular_width", "Annular width";
    ConnectionWidth, "connection_width", "Copper connection too narrow";
    DrillOutOfRange, "drill_out_of_range", "Hole size out of range";
    ViaDiameter, "via_diameter", "Via diameter";
    Padstack, "padstack", "Padstack is questionable";
    PadstackInvalid, "padstack_invalid", "Padstack is not valid";
    MicroviaDrillOutOfRange, "microvia_drill_out_of_range", "Microvia hole size out of range";
    MalformedMicroviaStackSpan, "malformed_microvia_stack_span", "Microvia stack has malformed span";
    MicroviaStackNotFilled, "microvia_stack_not_filled", "Microvia under microvia not filled";
    MicroviaStackDepth, "microvia_stack_depth", "Microvia stack too deep";
    HoleAspectRatio, "hole_aspect_ratio", "Hole too deep for its diameter";
    MicroviaCrossesCore, "microvia_crosses_core", "Microvia crosses core material";
    MicroviaSpansDielectrics, "microvia_spans_dielectrics", "Microvia spans more than one dielectric";
    CourtyardsOverlap, "courtyards_overlap", "Courtyards overlap";
    MissingCourtyard, "missing_courtyard", "Footprint has no courtyard defined";
    MalformedCourtyard, "malformed_courtyard", "Footprint has malformed courtyard";
    PthInsideCourtyard, "pth_inside_courtyard", "PTH inside courtyard";
    NpthInsideCourtyard, "npth_inside_courtyard", "NPTH inside courtyard";
    ItemOnDisabledLayer, "item_on_disabled_layer", "Item on a disabled copper layer";
    InvalidOutline, "invalid_outline", "Board has malformed outline";
    MissingFootprint, "missing_footprint", "Missing footprint";
    DuplicateFootprints, "duplicate_footprints", "Duplicate footprints";
    ExtraFootprint, "extra_footprint", "Extra footprint";
    NetConflict, "net_conflict", "Pad net doesn't match schematic";
    FootprintSymbolMismatch, "footprint_symbol_mismatch", "Footprint attributes don't match symbol";
    FootprintFiltersMismatch, "footprint_filters_mismatch", "Footprint doesn't match symbol's footprint filters";
    FootprintTypeMismatch, "footprint_type_mismatch", "Footprint component type doesn't match footprint pads";
    LibFootprintIssues, "lib_footprint_issues", "Footprint not found in libraries";
    LibFootprintMismatch, "lib_footprint_mismatch", "Footprint doesn't match copy in library";
    ThroughHolePadWithoutHole, "through_hole_pad_without_hole", "Through hole pad has no hole";
    Footprint, "footprint", "Footprint is not valid";
    FootprintScaledWithPads, "footprint_scaled_with_pads", "Footprint with pads is scaled (physical part size unchanged)";
    UnresolvedVariable, "unresolved_variable", "Unresolved text variable";
    AssertionFailure, "assertion_failure", "Assertion failure";
    GenericWarning, "generic_warning", "Warning";
    GenericError, "generic_error", "Error";
    CopperSliver, "copper_sliver", "Copper sliver";
    SolderMaskBridge, "solder_mask_bridge", "Solder mask aperture bridges items with different nets";
    SilkOverCopper, "silk_over_copper", "Silkscreen clipped by solder mask";
    SilkEdgeClearance, "silk_edge_clearance", "Silkscreen clipped by board edge";
    SilkOverlap, "silk_overlap", "Silkscreen clearance";
    TextHeight, "text_height", "Text height out of range";
    LineWidth, "line_width", "Line width out of range";
    LengthOutOfRange, "length_out_of_range", "Track length out of range";
    NetChainStubLength, "net_chain_stub_length", "Net chain stub length out of range";
    NetChainReturnPath, "net_chain_return_path", "Net chain routed without continuous copper on the required reference layer";
    NetChainTuningProfiles, "net_chain_tuning_profiles", "Net chain nets do not have consistent tuning profile assignment";
    SkewOutOfRange, "skew_out_of_range", "Skew between tracks out of range";
    TooManyVias, "too_many_vias", "Too many or too few vias on a connection";
    DiffPairGapOutOfRange, "diff_pair_gap_out_of_range", "Differential pair gap out of range";
    DiffPairUncoupledLengthTooLong, "diff_pair_uncoupled_length_too_long", "Differential uncoupled length too long";
    MirroredTextOnFrontLayer, "mirrored_text_on_front_layer", "Mirrored text on front layer";
    NonmirroredTextOnBackLayer, "nonmirrored_text_on_back_layer", "Non-Mirrored text on back layer";
    MissingTuningProfile, "missing_tuning_profile", "Missing tuning profile";
    TuningProfileTrackGeometries, "tuning_profile_track_geometries", "Tuning profile track geometries";
    TrackOnPostMachinedLayer, "track_on_post_machined_layer", "Track connected to post-machined or backdrilled layer";
    TrackNotCenteredOnVia, "track_not_centered_on_via", "Track endpoint not centered on via";
    FootprintSymbolFieldMismatch, "footprint_symbol_field_mismatch", "Footprint field does not match symbol field";
    ViaStitchOverlap, "via_stitch_overlap", "Via-stitching zones overlap for same net";
    CopperOutsideBoard, "copper_outside_board", "Copper outside board outline";
}
