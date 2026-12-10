//! The two messages around the file streams: the job in, the outcome out. A message is a 4-byte
//! big endian length and JSON, at most 64 KiB in and 256 KiB out.

use crate::run::{Job, Outcome};
use crate::stream::StreamError;
use std::io::{Read, Write};

const MAX_JOB: usize = 64 * 1024;
const MAX_OUTCOME: usize = 256 * 1024;

fn write_msg(w: &mut impl Write, json: &[u8], max: usize) -> Result<(), StreamError> {
    if json.len() > max {
        return Err(StreamError::TooBig("a message is too big"));
    }
    w.write_all(&(json.len() as u32).to_be_bytes())?;
    w.write_all(json)?;
    Ok(())
}

fn read_msg(r: &mut impl Read, max: usize) -> Result<Vec<u8>, StreamError> {
    let mut n = [0u8; 4];
    r.read_exact(&mut n)?;
    let n = u32::from_be_bytes(n) as usize;
    if n > max {
        return Err(StreamError::TooBig("a message is too big"));
    }
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

pub fn write_job(w: &mut impl Write, j: &Job) -> Result<(), StreamError> {
    write_msg(
        w,
        &serde_json::to_vec(j).map_err(|_| StreamError::Bad("job"))?,
        MAX_JOB,
    )
}

pub fn read_job(r: &mut impl Read) -> Result<Job, StreamError> {
    serde_json::from_slice(&read_msg(r, MAX_JOB)?)
        .map_err(|_| StreamError::Bad("the job is not valid"))
}

pub fn write_outcome(w: &mut impl Write, o: &Outcome) -> Result<(), StreamError> {
    write_msg(
        w,
        &serde_json::to_vec(o).map_err(|_| StreamError::Bad("outcome"))?,
        MAX_OUTCOME,
    )
}

pub fn read_outcome(r: &mut impl Read) -> Result<Outcome, StreamError> {
    serde_json::from_slice(&read_msg(r, MAX_OUTCOME)?)
        .map_err(|_| StreamError::Bad("the outcome is not valid"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_and_oversize_is_refused() {
        let j = Job {
            program: "/bin/echo".into(),
            args: vec!["hi".into()],
            timeout_s: 5,
            write: true,
            max_procs: 500,
        };
        let mut b = Vec::new();
        write_job(&mut b, &j).unwrap();
        assert_eq!(read_job(&mut b.as_slice()).unwrap(), j);
        // A length field larger than the limit is refused before any allocation.
        let huge = (MAX_JOB as u32 + 1).to_be_bytes();
        assert!(matches!(
            read_job(&mut huge.as_slice()),
            Err(StreamError::TooBig(_))
        ));
        let junk = [0u8, 0, 0, 2, b'{', b'x'];
        assert!(matches!(
            read_job(&mut junk.as_slice()),
            Err(StreamError::Bad(_))
        ));
    }
}
