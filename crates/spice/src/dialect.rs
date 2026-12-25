/// Whose rules a netlist follows where SPICE programs differ.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Dialect {
    pub pspice: bool,
    pub ltspice: bool,
    pub hspice: bool,
}

impl Dialect {
    pub const NGSPICE: Dialect = Dialect { pspice: false, ltspice: false, hspice: false };
    pub const PSPICE: Dialect = Dialect { pspice: true, ltspice: false, hspice: false };
    pub const LTSPICE: Dialect = Dialect { pspice: false, ltspice: true, hspice: false };
    /// Models written for either program. What KiCad uses unless told otherwise.
    pub const LTSPICE_PSPICE: Dialect = Dialect { pspice: true, ltspice: true, hspice: false };
    pub const HSPICE: Dialect = Dialect { pspice: false, ltspice: false, hspice: true };

    /// Reads ngspice's `ngbehavior`, such as `ltpsa`.
    pub fn named(behaviour: &str) -> Dialect {
        let pspice = behaviour.contains("ps");
        Dialect {
            pspice,
            ltspice: behaviour.contains("lt"),
            hspice: behaviour.contains("hs") && !pspice,
        }
    }
}
