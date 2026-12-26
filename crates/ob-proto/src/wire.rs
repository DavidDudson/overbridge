use rkyv::api::high::{HighDeserializer, HighSerializer, HighValidator};
use rkyv::bytecheck::CheckBytes;
use rkyv::rancor::Error;
use rkyv::ser::allocator::ArenaHandle;
use rkyv::util::AlignedVec;
use rkyv::{Archive, Deserialize, Serialize};

pub const RKYV: &str = "application/x-rkyv";
pub const RKYV_BUILD_HEADER: &str = "x-overbridge-rkyv-build";

#[expect(clippy::missing_errors_doc, reason = "the error is rkyv's own")]
pub fn encode<T>(value: &T) -> Result<Vec<u8>, Error>
where
    T: for<'a> Serialize<HighSerializer<AlignedVec, ArenaHandle<'a>, Error>>,
{
    Ok(rkyv::to_bytes::<Error>(value)?.to_vec())
}

#[expect(clippy::missing_errors_doc, reason = "the error is rkyv's own")]
pub fn decode<T>(bytes: &[u8]) -> Result<T, Error>
where
    T: Archive,
    T::Archived:
        for<'a> CheckBytes<HighValidator<'a, Error>> + Deserialize<T, HighDeserializer<Error>>,
{
    let archived = rkyv::access::<T::Archived, Error>(bytes)?;

    rkyv::deserialize::<T, Error>(archived)
}
