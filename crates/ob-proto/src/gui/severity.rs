#![expect(
    missing_copy_implementations,
    missing_debug_implementations,
    reason = "rkyv derives nothing on the resolver of a fieldless enum"
)]

wire_enum! {
    /// How much a held review finding matters; the panel's three tiers.
    #[derive(Hash, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
    #[rkyv(derive(Debug, Clone, Copy))]
    FindingSeverity {
        ChangeRequested => "change-requested",
        Nit => "nit",
        Future => "future",
    }
}
