//! The kinds of findings, with the names that KiCad has for them in projects and reports.

use ecad_finding::Severity;

macro_rules! kinds {
    ($($name:ident, $key:literal, $title:literal, $severity:ident;)*) => {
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

            /// How bad it is unless the project says otherwise.
            pub fn usual(self) -> Severity {
                match self {
                    $(Kind::$name => Severity::$severity,)*
                }
            }

            pub fn parse(key: &str) -> Option<Kind> {
                Kind::ALL.iter().copied().find(|k| k.key() == key)
            }
        }
    };
}

kinds! {
    DuplicateSheetNames, "duplicate_sheet_names", "Duplicate sheet names within a given sheet", Error;
    EndpointOffGrid, "endpoint_off_grid", "Symbol pin or wire end off connection grid", Warning;
    PinNotConnected, "pin_not_connected", "Pin not connected", Error;
    PinNotDriven, "pin_not_driven", "Input pin not driven by any Output pins", Error;
    PowerPinNotDriven, "power_pin_not_driven", "Input Power pin not driven by any Output Power pins", Error;
    DuplicatePins, "duplicate_pins", "Duplicate pins with different nets", Error;
    WiredImplicitPower, "wired_implicit_power", "Wired hidden power input pin also connects globally by name", Warning;
    PinToPin, "pin_to_pin", "Conflict problem between pins", Warning;
    GenericWarning, "generic-warning", "Warning", Warning;
    GenericError, "generic-error", "Error", Error;
    HierLabelMismatch, "hier_label_mismatch", "Mismatch between hierarchical labels and sheet pins", Error;
    FourWayJunction, "four_way_junction", "Four connection points are joined together", Ignore;
    LabelMultipleWires, "label_multiple_wires", "Label connects more than one wire", Warning;
    NoConnectConnected, "no_connect_connected", "A pin with a \"no connection\" flag is connected", Warning;
    NoConnectDangling, "no_connect_dangling", "Unconnected \"no connection\" flag", Warning;
    LabelDangling, "label_dangling", "Label not connected", Error;
    IsolatedPinLabel, "isolated_pin_label", "Label connected to only one pin", Warning;
    SimilarLabels, "similar_labels", "Labels are similar", Warning;
    SimilarPower, "similar_power", "Power pins are similar", Warning;
    SimilarLabelAndPower, "similar_label_and_power", "Power pin and label are similar", Warning;
    SingleGlobalLabel, "single_global_label", "Global label only appears once in the schematic", Ignore;
    SameLocalGlobalLabel, "same_local_global_label", "Local and global labels have same name", Warning;
    SameLocalGlobalPower, "same_local_global_power", "Local and global power symbols have same name", Warning;
    DifferentUnitFootprint, "different_unit_footprint", "Different footprint assigned in another unit of the symbol", Error;
    DifferentUnitNet, "different_unit_net", "Different net assigned to a shared pin in another unit of the symbol", Error;
    BusDefinitionConflict, "bus_definition_conflict", "Conflict between bus alias definitions across schematic sheets", Error;
    MultipleNetNames, "multiple_net_names", "More than one name given to this bus or net", Warning;
    NetNotBusMember, "net_not_bus_member", "Net is graphically connected to a bus but not a bus member", Warning;
    BusToBusConflict, "bus_to_bus_conflict", "Buses are graphically connected but share no bus members", Error;
    BusToNetConflict, "bus_to_net_conflict", "Invalid connection between bus and net items", Error;
    GroundPinNotGround, "ground_pin_not_ground", "Ground pin not connected to ground net", Warning;
    StackedPinName, "stacked_pin_name", "Pin name resembles stacked pin", Warning;
    FieldNameWhitespace, "field_name_whitespace", "Field name has leading or trailing whitespace", Warning;
    EmptyLabelName, "empty_label_name", "Label has an empty name", Error;
    EmptyPowerValue, "empty_power_value", "Power symbol has an empty value", Error;
    DuplicateSheetSuffix, "duplicate_sheet_suffix", "Reused sheets have the same reference suffix", Error;
    RefSuffixMismatch, "ref_suffix_mismatch", "Reference does not match its reused sheet", Warning;
    PinMapBadPad, "pin_map_bad_pad", "Pin map references a pad that does not exist on the footprint", Error;
    PinMapUnmappedPin, "pin_map_unmapped_pin", "Connected pin is not mapped to any footprint pad", Warning;
    PinMapDuplicatePad, "pin_map_duplicate_pad", "Two symbol pins are mapped to the same footprint pad", Error;
    PinMapStalePin, "pin_map_stale_pin", "Pin map references a pin number that no longer exists on the symbol", Warning;
    UnresolvedVariable, "unresolved_variable", "Unresolved text variable", Error;
    UndefinedNetclass, "undefined_netclass", "Undefined netclass", Error;
    SimulationModelIssue, "simulation_model_issue", "SPICE model issue", Ignore;
    WireDangling, "wire_dangling", "Wires not connected to anything", Error;
    LibSymbolIssues, "lib_symbol_issues", "Library symbol issue", Warning;
    LibSymbolMismatch, "lib_symbol_mismatch", "Symbol doesn't match copy in library", Warning;
    LibPartNotReleased, "lib_part_not_released", "Team library part is not released", Warning;
    FootprintLinkIssues, "footprint_link_issues", "Footprint link issue", Warning;
    FootprintFilter, "footprint_filter", "Assigned footprint doesn't match footprint filters", Ignore;
    Unannotated, "unannotated", "Symbol is not annotated", Error;
    ExtraUnits, "extra_units", "Symbol has more units than are defined", Error;
    MissingUnit, "missing_unit", "Symbol has units that are not placed", Warning;
    MissingInputPin, "missing_input_pin", "Symbol has input pins that are not placed", Warning;
    MissingBidiPin, "missing_bidi_pin", "Symbol has bidirectional pins that are not placed", Warning;
    MissingPowerPin, "missing_power_pin", "Symbol has power input pins that are not placed", Error;
    UnitValueMismatch, "unit_value_mismatch", "Units of same symbol have different values", Error;
    DuplicateReference, "duplicate_reference", "Duplicate reference designators", Error;
    BusEntryNeeded, "bus_entry_needed", "Bus Entry needed", Error;
    UnconnectedWireEndpoint, "unconnected_wire_endpoint", "Unconnected wire endpoint", Warning;
    VariantSymbolInvalid, "variant_symbol_invalid", "Variant symbol not found in libraries", Error;
    VariantSymbolIncompatible, "variant_symbol_incompatible", "Variant symbol is not pin-compatible", Warning;
}

/// The kind behind a name that differs between KiCad's exclusions and its reports. Exclusions of
/// KiCad 11 have names such as `ERCET_PIN_NOT_DRIVEN`; without the start, most are the key in
/// capitals.
pub(crate) fn of_exclusion(name: &str) -> Option<Kind> {
    let name = name.strip_prefix("ERCET_")?;
    Some(match name {
        "DUPLICATE_SHEET_NAME" => Kind::DuplicateSheetNames,
        "POWERPIN_NOT_DRIVEN" => Kind::PowerPinNotDriven,
        "HIERARCHICAL_LABEL" => Kind::HierLabelMismatch,
        "NOCONNECT_CONNECTED" => Kind::NoConnectConnected,
        "NOCONNECT_NOT_CONNECTED" => Kind::NoConnectDangling,
        "LABEL_NOT_CONNECTED" => Kind::LabelDangling,
        "LABEL_SINGLE_PIN" => Kind::IsolatedPinLabel,
        "DIFFERENT_UNIT_FP" => Kind::DifferentUnitFootprint,
        "DIFFERENT_UNIT_VALUE" => Kind::UnitValueMismatch,
        "MISSING_POWER_INPUT_PIN" => Kind::MissingPowerPin,
        "BUS_ALIAS_CONFLICT" => Kind::BusDefinitionConflict,
        "DRIVER_CONFLICT" => Kind::MultipleNetNames,
        "BUS_ENTRY_CONFLICT" => Kind::NetNotBusMember,
        "SIMULATION_MODEL" => Kind::SimulationModelIssue,
        "FOOTPRINT_FILTERS" => Kind::FootprintFilter,
        "STACKED_PIN_SYNTAX" => Kind::StackedPinName,
        "DUPLICATE_PIN_ERROR" => Kind::DuplicatePins,
        "PIN_TO_PIN_WARNING" | "PIN_TO_PIN_ERROR" => Kind::PinToPin,
        "GENERIC_WARNING" => Kind::GenericWarning,
        "GENERIC_ERROR" => Kind::GenericError,
        other => Kind::parse(&other.to_lowercase())?,
    })
}

/// The name of a kind in the exclusions of KiCad 11.
pub(crate) fn for_exclusion(kind: Kind, is_error: bool) -> String {
    let name = match kind {
        Kind::DuplicateSheetNames => "DUPLICATE_SHEET_NAME",
        Kind::PowerPinNotDriven => "POWERPIN_NOT_DRIVEN",
        Kind::HierLabelMismatch => "HIERARCHICAL_LABEL",
        Kind::NoConnectConnected => "NOCONNECT_CONNECTED",
        Kind::NoConnectDangling => "NOCONNECT_NOT_CONNECTED",
        Kind::LabelDangling => "LABEL_NOT_CONNECTED",
        Kind::IsolatedPinLabel => "LABEL_SINGLE_PIN",
        Kind::DifferentUnitFootprint => "DIFFERENT_UNIT_FP",
        Kind::UnitValueMismatch => "DIFFERENT_UNIT_VALUE",
        Kind::MissingPowerPin => "MISSING_POWER_INPUT_PIN",
        Kind::BusDefinitionConflict => "BUS_ALIAS_CONFLICT",
        Kind::MultipleNetNames => "DRIVER_CONFLICT",
        Kind::NetNotBusMember => "BUS_ENTRY_CONFLICT",
        Kind::SimulationModelIssue => "SIMULATION_MODEL",
        Kind::FootprintFilter => "FOOTPRINT_FILTERS",
        Kind::StackedPinName => "STACKED_PIN_SYNTAX",
        Kind::DuplicatePins => "DUPLICATE_PIN_ERROR",
        Kind::GenericWarning => "GENERIC_WARNING",
        Kind::GenericError => "GENERIC_ERROR",
        Kind::PinToPin if is_error => "PIN_TO_PIN_ERROR",
        Kind::PinToPin => "PIN_TO_PIN_WARNING",
        _ => return format!("ERCET_{}", kind.key().to_uppercase()),
    };
    format!("ERCET_{name}")
}
