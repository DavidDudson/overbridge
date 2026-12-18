//! The attach stream decoder: framing across chunks, limits and unknown tags.

use ob_terminal::{Frame, FrameDecoder, FrameError};
use pretty_assertions::assert_eq;

fn wire(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(
        &u32::try_from(payload.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(payload);
    out
}

#[test]
fn two_frames_in_one_chunk() {
    let mut bytes = wire(0, b"hi");
    bytes.extend(wire(1, b"{}"));

    let frames = FrameDecoder::default().push(&bytes);

    assert_eq!(
        frames,
        Ok(vec![
            Frame::Output(b"hi".to_vec()),
            Frame::Exit(b"{}".to_vec())
        ])
    );
}

#[test]
fn a_frame_split_at_every_byte_still_arrives_once() {
    let bytes = wire(0, b"hello");
    let mut decoder = FrameDecoder::default();
    let mut frames = Vec::new();

    for byte in &bytes {
        frames.extend(decoder.push(&[*byte]).unwrap_or_default());
    }

    assert_eq!(frames, vec![Frame::Output(b"hello".to_vec())]);
}

#[test]
fn unknown_tags_are_skipped_not_fatal() {
    let mut bytes = wire(9, b"future");
    bytes.extend(wire(0, b"ok"));

    let frames = FrameDecoder::default().push(&bytes);

    assert_eq!(frames, Ok(vec![Frame::Output(b"ok".to_vec())]));
}

#[test]
fn an_oversized_header_is_refused_and_drops_the_buffer() {
    let mut decoder = FrameDecoder::new(4);

    let refused = decoder.push(&wire(0, b"too long"));
    let after = decoder.push(&wire(0, b"ok"));

    assert_eq!(refused, Err(FrameError::TooLarge { length: 8, max: 4 }));
    assert_eq!(after, Ok(vec![Frame::Output(b"ok".to_vec())]));
}
