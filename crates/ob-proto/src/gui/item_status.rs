#![expect(
    missing_copy_implementations,
    missing_debug_implementations,
    reason = "rkyv derives nothing on the resolver of a fieldless enum"
)]

wire_enum! {
    /// What a diff did to one function or type.
    #[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
    #[rkyv(derive(Debug))]
    ItemStatus {
        Added => "added",
        Removed => "removed",
        Changed => "changed",
        Renamed => "renamed",
        Moved => "moved",
    }
}
