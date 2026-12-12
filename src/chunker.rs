//! SiYuan dejavu repository chunk boundaries (restic/chunker v0.5.0).
use std::io::{self, BufRead, BufReader, Read};

pub const MIN_SIZE: usize = 512 * 1024;
pub const MAX_SIZE: usize = 8 * 1024 * 1024;
const POLYNOMIAL: u64 = 0x3da3358b4dc173;
const DEGREE: u32 = POLYNOMIAL.ilog2();
const WINDOW: usize = 64;
const MASK: u64 = (1 << 20) - 1;

// A rolling Rabin fingerprint is the remainder of the last 64 bytes in
// GF(2)[x]. Precompute both the reduction and the oldest byte's contribution.
static REDUCE: [u64; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let high = (i as u64) << DEGREE;
        let mut value = high;
        let mut bit = 8;
        while bit > 0 {
            bit -= 1;
            if value & (1 << (DEGREE + bit)) != 0 {
                value ^= POLYNOMIAL << bit;
            }
        }
        table[i] = high ^ value;
        i += 1;
    }
    table
};

const fn append(hash: u64, byte: u8) -> u64 {
    ((hash << 8) | byte as u64) ^ REDUCE[(hash >> (DEGREE - 8)) as usize]
}

static REMOVE: [u64; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u64;
        let mut n = WINDOW - 1;
        while n > 0 {
            value = append(value, 0);
            n -= 1;
        }
        table[i] = value;
        i += 1;
    }
    table
};

pub struct Chunker<R> {
    input: BufReader<R>,
    chunk: Vec<u8>,
    done: bool,
}

impl<R: Read> Chunker<R> {
    pub fn new(input: R) -> Self {
        Self {
            input: BufReader::new(input),
            chunk: Vec::with_capacity(8192),
            done: false,
        }
    }

    /// Returns a borrowed chunk, reusing its allocation for the next read.
    /// A read error ends the stream without yielding the unfinished chunk.
    pub fn next_chunk(&mut self) -> io::Result<Option<&[u8]>> {
        if self.done {
            return Ok(None);
        }
        let first = self.chunk.is_empty();
        self.chunk.clear();
        let mut hash = 0;
        loop {
            let block = match self.input.fill_buf() {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.done = true;
                    return Err(e);
                }
            };
            if block.is_empty() {
                self.done = true;
                // dejavu hashes every sub-minimum file once, including empty files.
                return Ok((first || !self.chunk.is_empty()).then_some(&self.chunk));
            }
            let start = self.chunk.len();
            let n = block.len().min(MAX_SIZE - start);
            self.chunk.extend_from_slice(&block[..n]);
            // By the first permissible split, all earlier bytes have rolled out.
            for i in start.max(MIN_SIZE - WINDOW)..self.chunk.len() {
                if i >= MIN_SIZE {
                    hash ^= REMOVE[self.chunk[i - WINDOW] as usize];
                }
                hash = append(hash, self.chunk[i]);
                if i + 1 >= MIN_SIZE && (hash & MASK == 0 || i + 1 == MAX_SIZE) {
                    self.chunk.truncate(i + 1);
                    self.input.consume(i + 1 - start);
                    return Ok(Some(&self.chunk));
                }
            }
            self.input.consume(n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Compare both the boundaries and bytes, independent of repository hashing.
    fn chunks(input: impl Read) -> Vec<(usize, u64)> {
        let mut stream = Chunker::new(input);
        let mut result = Vec::new();
        while let Some(data) = stream.next_chunk().unwrap() {
            let fnv = data.iter().fold(0xcbf29ce484222325_u64, |hash, &byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
            result.push((data.len(), fnv));
        }
        assert!(stream.next_chunk().unwrap().is_none());
        result
    }

    #[test]
    fn matches_go_chunker_for_short_reads() {
        // Generated with restic/chunker v0.5.0 NewWithBoundaries and Go
        // hash/fnv.New64a over each chunk. Use deliberately uneven short reads.
        let mut state = 0x7258a981_u32;
        let mut input = io::repeat(0).take(16 * 1024 * 1024 + 123);
        let stream = Reader(move |buf: &mut [u8]| {
            let size = buf.len().min(1739);
            let n = input.read(&mut buf[..size])?;
            for byte in &mut buf[..n] {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *byte = state as u8;
            }
            Ok(n)
        });
        assert_eq!(
            chunks(stream),
            [
                (850618, 0x2febf8237d7d4711),
                (733915, 0xd7794f59733140cd),
                (1086580, 0xc71cb3b48b204d53),
                (3071496, 0x0621fc7e47cdd458),
                (591503, 0xa53f069a14a4bd69),
                (1085754, 0xf5971b1faf5e8970),
                (1294525, 0x5577397c34ffd38c),
                (994875, 0xb10ddc1d797c134a),
                (2330794, 0x98ebfb25cc1c6f14),
                (1591266, 0x81a2c0ad3b23bdea),
                (1062590, 0x0c956e45877be9d8),
                (1212289, 0x759f4488fe3ff903),
                (871134, 0x6cbc7c9320cc8331),
            ]
        );
    }

    #[test]
    fn matches_go_minimum_maximum_and_empty_file_handling() {
        assert_eq!(chunks(io::empty()), [(0, 0xcbf29ce484222325)]);
        assert_eq!(
            chunks(io::repeat(0).take(2 * MIN_SIZE as u64)),
            [(MIN_SIZE, 0xfc31bff590c22325); 2]
        );
        assert_eq!(
            chunks(io::repeat(0xff).take(MAX_SIZE as u64 + 17)),
            [(MAX_SIZE, 0x849812f6b2a22325), (17, 0xe7cf8839621e58de)]
        );
    }

    struct Reader<F>(F);
    impl<F: FnMut(&mut [u8]) -> io::Result<usize>> Read for Reader<F> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            (self.0)(buf)
        }
    }

    #[test]
    fn retries_interruption_and_never_yields_partial_data_after_io_error() {
        let mut interrupted = false;
        let mut input = io::repeat(0).take(MIN_SIZE as u64 + 7);
        let mut stream = Chunker::new(Reader(move |buf: &mut [u8]| {
            if !interrupted {
                interrupted = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            match input.read(buf)? {
                0 => Err(io::Error::other("read failed")),
                n => Ok(n),
            }
        }));
        assert_eq!(stream.next_chunk().unwrap().unwrap().len(), MIN_SIZE);
        assert!(stream.next_chunk().is_err());
        assert!(stream.next_chunk().unwrap().is_none());
    }
}
