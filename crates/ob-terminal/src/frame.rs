//! The attach stream decoder is `ob-frame`'s; the GUI terminal reads it through here.

pub use ob_frame::{DEFAULT_MAX_PAYLOAD, Frame, FrameDecoder, FrameError, TAG_EXIT, TAG_OUTPUT};
