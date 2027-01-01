#![expect(
    missing_copy_implementations,
    missing_debug_implementations,
    reason = "rkyv derives nothing on the resolver of a fieldless enum"
)]

wire_enum! {
    /// What decided a block's verdict (`Judged`).
    #[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
    #[rkyv(derive(Debug, Clone, Copy))]
    Decider {
        Syntax => "syntax",
        Agent => "agent",
    }
}
