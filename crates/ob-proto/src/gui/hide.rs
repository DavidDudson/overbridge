#![expect(
    missing_copy_implementations,
    missing_debug_implementations,
    reason = "rkyv derives nothing on the resolver of a fieldless enum"
)]

wire_enum! {
    /// Why a file or a change block of a diff is not worth reading (`ob_diff::Noise`).
    #[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
    #[rkyv(derive(Debug, Clone, Copy))]
    HideReason {
        Format => "format",
        Imports => "imports",
        Moved => "moved",
        Comments => "comments",
        Generated => "generated",
        Renamed => "renamed",
        Mode => "mode",
        Tests => "tests",
        Repeated => "repeated",
        Docs => "docs",
        Identifiers => "identifiers",
        Threaded => "threaded",
        Modifiers => "modifiers",
        Mirrors => "mirrors",
    }
}
