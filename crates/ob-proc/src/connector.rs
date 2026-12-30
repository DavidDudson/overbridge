//! The kernel's process events: the netlink proc connector (`cn_proc`). Linux only; [`parse`] is pure.

use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::net::netlink::{CONNECTOR, SocketAddrNetlink};
use rustix::net::sockopt::{Timeout, set_socket_recv_buffer_size, set_socket_timeout};
use rustix::net::{AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType};

const CN_IDX_PROC: u32 = 1;
const CN_VAL_PROC: u32 = 1;
const PROC_CN_MCAST_LISTEN: u32 = 1;
const NLMSG_DONE: u16 = 3;
/// The netlink header, the connector header and the event's own header.
const NL_HEADER: usize = 16;
const CN_HEADER: usize = 20;
const EVENT_HEADER: usize = 16;
const EVENT_AT: usize = NL_HEADER + CN_HEADER;
const LISTEN_BYTES: usize = EVENT_AT + 4;
const ACK: u32 = 0;
const FORK: u32 = 1;
const EXEC: u32 = 2;
const EXIT: u32 = 0x8000_0000;
/// Room for a burst of events between reads.
const BUFFER_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A new process; threads are not told.
    Fork {
        parent: u32,
        child: u32,
    },
    Exec {
        pid: u32,
    },
    Exit {
        pid: u32,
    },
    /// The answer to the subscription: zero, or the errno that refused it.
    Ack {
        error: u32,
    },
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    slice.try_into().ok().map(u32::from_ne_bytes)
}

/// The event one datagram carries, if it is one of ours.
#[must_use]
pub fn parse(datagram: &[u8]) -> Option<Event> {
    let event = datagram.get(EVENT_AT..)?;
    let data = |index: usize| {
        let at = index.checked_mul(4)?.checked_add(EVENT_HEADER)?;
        word(event, at)
    };

    match word(event, 0)? {
        ACK => Some(Event::Ack { error: data(0)? }),
        // parent pid, parent tgid, child pid, child tgid
        FORK => (data(2)? == data(3)?).then_some(Event::Fork {
            parent: data(1)?,
            child: data(3)?,
        }),
        EXEC => Some(Event::Exec { pid: data(1)? }),
        EXIT => (data(0)? == data(1)?).then_some(Event::Exit { pid: data(1)? }),
        _ => None,
    }
}

fn listen_message() -> Vec<u8> {
    let length = u32::try_from(LISTEN_BYTES).unwrap_or_default();
    [
        length.to_ne_bytes().as_slice(),
        &NLMSG_DONE.to_ne_bytes(),
        &[0; 10],
        &CN_IDX_PROC.to_ne_bytes(),
        &CN_VAL_PROC.to_ne_bytes(),
        &[0; 8],
        &4_u16.to_ne_bytes(),
        &[0; 2],
        &PROC_CN_MCAST_LISTEN.to_ne_bytes(),
    ]
    .concat()
}

#[derive(Debug, Clone, Copy)]
pub enum Received {
    Event(Event),
    /// The kernel dropped events because they were not read in time.
    Lost,
    /// Nothing within the wait.
    Idle,
    /// A message that is not one of ours.
    Ignored,
}

#[derive(Debug)]
pub struct Connector(std::os::fd::OwnedFd);

impl Connector {
    /// Subscribes to process events, each read waiting at most `wait`.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the kernel refuses: older kernels want `CAP_NET_ADMIN`, and a container may not have the
    /// connector at all. No answer within `wait` is a refusal too.
    pub fn open(wait: Duration) -> std::io::Result<Self> {
        let socket = rustix::net::socket_with(
            AddressFamily::NETLINK,
            SocketType::DGRAM,
            SocketFlags::CLOEXEC,
            Some(CONNECTOR),
        )?;
        rustix::net::bind(&socket, &SocketAddrNetlink::new(0, CN_IDX_PROC))?;
        set_socket_timeout(&socket, Timeout::Recv, Some(wait))?;
        // a smaller buffer only loses events sooner
        set_socket_recv_buffer_size(&socket, BUFFER_BYTES).unwrap_or_default();
        rustix::net::send(&socket, &listen_message(), SendFlags::empty())?;
        let connector = Self(socket);

        // events of other subscribers may arrive before the answer
        let asked = Instant::now();
        while asked.elapsed() < wait {
            match connector.receive()? {
                Received::Event(Event::Ack { error: 0 }) => return Ok(connector),
                Received::Event(Event::Ack { error }) => {
                    let code = i32::try_from(error).unwrap_or_default();
                    return Err(std::io::Error::from_raw_os_error(code));
                }
                Received::Event(_) | Received::Lost | Received::Ignored => {}
                Received::Idle => break,
            }
        }
        Err(std::io::ErrorKind::TimedOut.into())
    }

    /// # Errors
    ///
    /// Returns `Err` when the socket fails for good.
    pub fn receive(&self) -> std::io::Result<Received> {
        let mut buffer = [0_u8; 512];
        match rustix::net::recv(&self.0, &mut buffer[..], RecvFlags::empty()) {
            Ok((length, _)) => Ok(buffer
                .get(..length)
                .and_then(parse)
                .map_or(Received::Ignored, Received::Event)),
            Err(Errno::NOBUFS) => Ok(Received::Lost),
            Err(Errno::AGAIN | Errno::INTR) => Ok(Received::Idle),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn datagram(what: u32, data: &[u32]) -> Vec<u8> {
        let mut bytes = vec![0; EVENT_AT];
        bytes.extend(what.to_ne_bytes());
        bytes.extend([0; EVENT_HEADER - 4]);
        bytes.extend(data.iter().flat_map(|value| value.to_ne_bytes()));
        bytes
    }

    #[rstest]
    #[case(FORK, &[7, 7, 9, 9], Some(Event::Fork { parent: 7, child: 9 }))]
    #[case(FORK, &[7, 7, 10, 9], None)]
    #[case(EXEC, &[9, 9], Some(Event::Exec { pid: 9 }))]
    #[case(EXIT, &[9, 9, 0, 0], Some(Event::Exit { pid: 9 }))]
    #[case(EXIT, &[10, 9, 0, 0], None)]
    #[case(ACK, &[1], Some(Event::Ack { error: 1 }))]
    #[case(0x200, &[9, 9], None)]
    fn an_event_is_read_from_its_datagram(
        #[case] what: u32,
        #[case] data: &[u32],
        #[case] expected: Option<Event>,
    ) {
        assert_eq!(parse(&datagram(what, data)), expected);
    }

    #[test]
    fn a_cut_datagram_is_no_event() {
        assert_eq!(parse(&datagram(EXEC, &[9])), None);
    }
}
