//! The codecs behind `node:zlib`, held between chunks.
//!
//! Node's `zlib` module is not "compress this buffer": it is one codec object
//! alive across however many chunks a stream feeds it, with a flush kind the
//! caller chooses and a trailer written at the end. `zlib.createGzip()` in a
//! pipeline is the reason — a build tool gzips a 5 MB file in 64 kB writes and
//! never holds the whole thing.
//!
//! So this file holds the state, not the buffer:
//!
//! * deflate, deflate-raw and gzip are `miniz_oxide`'s incremental compressor
//!   and decompressor (the crate `native.rs` already used for the one-shot
//!   calls, so there is one deflate implementation in the binary and not two).
//!   miniz has no gzip framing, so the container — header, CRC-32 and length
//!   trailer — is written here, and the decoder holds back the last eight bytes
//!   of the stream to check the trailer against what it produced.
//! * brotli is the `brotli` crate's push-side encoder and decoder, which take
//!   bytes through `Write` and give them back through the same.
//! * zstd is the `zstd` crate's `Encoder` and write-side `Decoder`, which have
//!   the same `Write` shape as brotli. A zstd stream is a *frame* with its own
//!   magic, and its failures carry codes from `zstd_errors.h` rather than
//!   zlib's `Z_DATA_ERROR`, so `Failure` below carries a code and an errno
//!   instead of a bare sentence.
//!
//! The registry below is the JS side's handle on a codec: an id in, chunks in,
//! chunks out. Nothing here calls into V8, and nothing here blocks (a codec
//! call is a memcpy and a huffman pass over the chunk it was given).

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock};

use miniz_oxide::deflate::core::{
    compress as deflate_step, create_comp_flags_from_zip_params, CompressorOxide, TDEFLFlush,
    TDEFLStatus,
};
use miniz_oxide::inflate::stream::{inflate as inflate_step, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

/// Output scratch for one step. The result is extended chunk by chunk, so this
/// is the only buffer a codec allocates per call.
const STEP: usize = 32 * 1024;

/// CRC-32 (the gzip polynomial), over `seed` continued by `data`. The one copy:
/// `native.rs`'s one-shot gzip calls through here too.
pub fn crc32(seed: u32, data: &[u8]) -> u32 {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for n in 0..256u32 {
            let mut c = n;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
            }
            t[n as usize] = c;
        }
        t
    });
    let mut c = !seed;
    for &b in data {
        c = table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

/// What a stream is for. The names are the ones `native.rs` gives the JS side.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Deflate,
    DeflateRaw,
    Gzip,
    Inflate,
    InflateRaw,
    Gunzip,
    BrotliCompress,
    BrotliDecompress,
    ZstdCompress,
    ZstdDecompress,
}

impl Kind {
    pub fn from_name(s: &str) -> Option<Kind> {
        Some(match s {
            "deflate" => Kind::Deflate,
            "deflate-raw" => Kind::DeflateRaw,
            "gzip" => Kind::Gzip,
            "inflate" => Kind::Inflate,
            "inflate-raw" => Kind::InflateRaw,
            "gunzip" => Kind::Gunzip,
            "brotli-compress" => Kind::BrotliCompress,
            "brotli-decompress" => Kind::BrotliDecompress,
            "zstd-compress" => Kind::ZstdCompress,
            "zstd-decompress" => Kind::ZstdDecompress,
            _ => return None,
        })
    }
}

/// The options Node accepts, as it accepts them. Everything unsupported here is
/// accepted and ignored, which is what a codec does with a `memLevel` it was
/// not built to vary.
#[derive(Default, serde::Deserialize)]
struct Opts {
    #[serde(default)]
    level: Option<i32>,
    #[serde(rename = "windowBits", default, deserialize_with = "opt_num")]
    window_bits: Option<i32>,
    #[serde(default, deserialize_with = "opt_num")]
    strategy: Option<i32>,
    /// BROTLI_PARAM_QUALITY, and BROTLI_PARAM_LGWIN.
    #[serde(default, deserialize_with = "opt_num")]
    quality: Option<i32>,
    #[serde(default, deserialize_with = "opt_num")]
    lgwin: Option<i32>,

    /// The `params` object of a zstd call, as Node takes it: a map keyed by
    /// the number of a `ZSTD_c_*` constant. Kept as strings because that is
    /// what a JSON object has, and read back as numbers in `zstd_cparams`.
    #[serde(default)]
    zparams: HashMap<String, f64>,
}

/// `serde_json` gives `null` for an absent key and a number otherwise; the
/// options object the JS side sends always carries every key, `null` when the
/// caller did not name one.
fn opt_num<'de, D>(d: D) -> Result<Option<i32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    let v = Option::<f64>::deserialize(d)?;
    Ok(v.map(|x| x as i32))
}

/// A codec failure with the pair Node reports for it: `code` is the string a
/// caller branches on, `errno` the number beside it, and `msg` the sentence.
/// zlib's own failures are all `Z_DATA_ERROR` / `-3`; a Zstd frame carries a
/// code from `zstd_errors.h` instead, which is why the pair travels with the
/// error rather than being decided by whoever catches it.
pub struct Failure {
    pub code: &'static str,
    pub errno: i32,
    pub msg: String,
}

impl Failure {
    /// The zlib answer: what `Z_DATA_ERROR` means, and what every deflate,
    /// gzip and brotli failure in this file has always been.
    fn data(msg: String) -> Failure {
        Failure {
            code: "Z_DATA_ERROR",
            errno: -3,
            msg,
        }
    }

    fn zstd(code: &'static str, errno: i32, msg: impl Into<String>) -> Failure {
        Failure {
            code,
            errno,
            msg: msg.into(),
        }
    }
}

impl From<String> for Failure {
    fn from(msg: String) -> Failure {
        Failure::data(msg)
    }
}

impl From<&str> for Failure {
    fn from(msg: &str) -> Failure {
        Failure::data(msg.to_string())
    }
}

/// Where a brotli encoder or decoder puts its bytes: a buffer the caller drains
/// after every step.
#[derive(Clone)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut v) = self.0.lock() {
            v.extend_from_slice(b);
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn take(sink: &Arc<Mutex<Vec<u8>>>) -> Vec<u8> {
    match sink.lock() {
        Ok(mut v) => std::mem::take(&mut *v),
        Err(_) => Vec::new(),
    }
}

/// One codec, alive across chunks.
enum Inner {
    Def {
        c: Box<CompressorOxide>,
        /// gzip's running checksum and length, `None` for zlib and raw.
        gz: Option<(u32, u64)>,
        /// Whether the first bytes have gone out: a gzip stream starts with
        /// its ten-byte header, and miniz writes raw deflate with no container
        /// of its own, so the header is ours to write — once, at the front.
        started: bool,
    },
    Inf {
        d: Box<InflateState>,
        fmt: DataFormat,
        /// gzip's trailing eight bytes, never fed to the inflater: the last
        /// bytes of the stream are the checksum and the length, and they can
        /// only be checked once the rest has been decoded.
        tail: Vec<u8>,
        gz: bool,
        /// Bytes held until the gzip header is complete: it is ten bytes plus
        /// whatever the flags name, and a chunk boundary can fall inside it.
        head: Vec<u8>,
        /// Whether that header has been read off the front.
        hdr: bool,
        /// Running CRC-32 and length of what came out, for the trailer check.
        crc: u32,
        len: u64,
        done: bool,
    },
    BrC {
        w: Option<Box<brotli::CompressorWriter<Sink>>>,
        sink: Arc<Mutex<Vec<u8>>>,
    },
    BrD {
        w: Option<Box<brotli::DecompressorWriter<Sink>>>,
        sink: Arc<Mutex<Vec<u8>>>,
    },
    Zc {
        w: Option<Box<zstd::stream::write::Encoder<'static, Sink>>>,
        sink: Arc<Mutex<Vec<u8>>>,
    },
    Zd {
        w: Option<Box<zstd::stream::write::Decoder<'static, Sink>>>,
        sink: Arc<Mutex<Vec<u8>>>,
        /// The first bytes of the stream, held until the frame magic is whole:
        /// a chunk can be shorter than the four bytes it takes to tell a Zstd
        /// frame from anything else, and those bytes cannot be taken back out
        /// of a decoder that has already swallowed them.
        head: Vec<u8>,
        started: bool,
    },
}

// zstd's encoder keeps its `CCtx` behind a raw pointer, so the crate's type is
// `!Send` by construction. The codec only ever moves between threads inside the
// registry below, which hands it out under a mutex for one call at a time, and
// a `CCtx` has no thread affinity of its own — zstd's own contract is one user
// at a time, which the mutex is.
unsafe impl Send for Codec {}

pub struct Codec {
    inner: Inner,
}

impl Codec {
    pub fn new(kind: Kind, opts_json: &str) -> Result<Codec, Failure> {
        let o: Opts = serde_json::from_str(opts_json).unwrap_or_default();
        let inner = match kind {
            Kind::Deflate | Kind::DeflateRaw | Kind::Gzip => {
                let level = o.level.unwrap_or(-1);
                // zlib's own convention, which is what Node passes through:
                // a positive window is the zlib wrapper, negative is raw.
                let wbits = match kind {
                    Kind::Deflate => o.window_bits.unwrap_or(15).clamp(9, 15),
                    _ => -o.window_bits.unwrap_or(15).clamp(9, 15),
                };
                let flags = create_comp_flags_from_zip_params(level, wbits, o.strategy.unwrap_or(0));
                let c = Box::new(CompressorOxide::new(flags));
                let gz = if kind == Kind::Gzip {
                    // The gzip header Node writes: no name, no comment, no extra
                    // field, mtime 0, OS byte 0xFF ("unknown") — the same ten
                    // bytes `native.rs` writes for the one-shot call, so the two
                    // cannot disagree about the container.
                    Some((0u32, 0u64))
                } else {
                    None
                };
                Inner::Def {
                    c,
                    gz,
                    started: false,
                }
            }
            Kind::Inflate | Kind::InflateRaw | Kind::Gunzip => {
                let fmt = if kind == Kind::Inflate {
                    DataFormat::Zlib
                } else {
                    DataFormat::Raw
                };
                Inner::Inf {
                    d: Box::new(InflateState::new(fmt)),
                    fmt,
                    tail: Vec::new(),
                    gz: kind == Kind::Gunzip,
                    head: Vec::new(),
                    hdr: false,
                    crc: 0,
                    len: 0,
                    done: false,
                }            }
            Kind::BrotliCompress => {
                let sink = Arc::new(Mutex::new(Vec::new()));
                // BROTLI_DEFAULT_QUALITY is 11 and BROTLI_DEFAULT_WINDOW is 22,
                // which is what Node passes when the caller names neither.
                let quality = o.quality.unwrap_or(11).clamp(0, 11) as u32;
                let lgwin = o.lgwin.unwrap_or(22).clamp(10, 24) as u32;
                let w = brotli::CompressorWriter::new(Sink(sink.clone()), 4096, quality, lgwin);
                Inner::BrC {
                    w: Some(Box::new(w)),
                    sink,
                }
            }
            Kind::BrotliDecompress => {
                let sink = Arc::new(Mutex::new(Vec::new()));
                let w = brotli::DecompressorWriter::new(Sink(sink.clone()), 4096);
                Inner::BrD {
                    w: Some(Box::new(w)),
                    sink,
                }
            }
            Kind::ZstdCompress => {
                let sink = Arc::new(Mutex::new(Vec::new()));
                // ZSTD_CLEVEL_DEFAULT is 3, which is what Node passes when the
                // caller names no level in `params`.
                let level = zstd_level(&o.zparams);
                let mut w = zstd::stream::write::Encoder::new(Sink(sink.clone()), level)
                    .map_err(zstd_io)?;
                // The level is already set by the constructor, so the map's own
                // `ZSTD_c_compressionLevel` is the one entry `zstd_cparams`
                // leaves out: applying it after the others would reset them.
                for p in zstd_cparams(&o.zparams) {
                    // A parameter this zstd build does not accept is refused by
                    // the stream; the deflate half above ignores an option it
                    // cannot honour in the same way, and a caller that named it
                    // gets a frame that still decodes.
                    let _ = w.set_parameter(p);
                }
                Inner::Zc {
                    w: Some(Box::new(w)),
                    sink,
                }
            }
            Kind::ZstdDecompress => {
                let sink = Arc::new(Mutex::new(Vec::new()));
                let w = zstd::stream::write::Decoder::new(Sink(sink.clone())).map_err(zstd_io)?;
                Inner::Zd {
                    w: Some(Box::new(w)),
                    sink,
                    head: Vec::new(),
                    started: false,
                }
            }
        };
        Ok(Codec { inner })
    }

    /// One chunk in, whatever the codec can emit now. `flush` is `None` while
    /// the caller is still feeding, and the finish call is `finish`.
    pub fn write(&mut self, data: &[u8], flush: TDEFLFlush) -> Result<Vec<u8>, Failure> {
        match &mut self.inner {
            Inner::Def { c, gz, started } => {
                let mut out = Vec::new();
                if let Some((crc, len)) = gz.as_mut() {
                    *crc = crc32(*crc, data);
                    *len += data.len() as u64;
                    if !*started {
                        *started = true;
                        out.extend_from_slice(&gzip_header());
                    }
                }
                out.extend(deflate_all(c, data, flush)?);
                Ok(out)
            }
            Inner::Inf {
                d,
                fmt,
                tail,
                gz,
                head,
                hdr,
                crc,
                len,
                ..
            } => {
                if !*gz {
                    return inflate_all(d, *fmt, data, MZFlush::None).map_err(Failure::from);
                }
                // A gzip member is a header, a raw deflate stream, and eight
                // bytes of trailer, and a chunk boundary can fall in any of the
                // three. The header is read off first; the trailer is held back
                // (feeding it to the inflater is a `invalid distance too far
                // back` on the last chunk) and checked at `finish`.
                let mut body: Vec<u8> = Vec::new();
                if !*hdr {
                    let mut pending = std::mem::take(head);
                    pending.extend_from_slice(data);
                    match gzip_header_len(&pending) {
                        None => {
                            *head = pending;
                            return Ok(Vec::new());
                        }
                        Some(n) => {
                            *hdr = true;
                            let rest = pending.split_off(n.min(pending.len()));
                            body = rest;
                        }
                    }
                } else {
                    body.extend_from_slice(data);
                }
                let mut buf = std::mem::take(tail);
                buf.extend_from_slice(&body);
                let mut feed = Vec::new();
                if buf.len() > 8 {
                    let cut = buf.len() - 8;
                    feed = buf[..cut].to_vec();
                    *tail = buf[cut..].to_vec();
                } else {
                    *tail = buf;
                }
                let out = if feed.is_empty() {
                    Vec::new()
                } else {
                    inflate_all(d, *fmt, &feed, MZFlush::None)?
                };
                *crc = crc32(*crc, &out);
                *len += out.len() as u64;
                Ok(out)
            }
            // A brotli codec's sink fills as its own buffer (4 kB) turns over,
            // so output arrives while the caller is still feeding. `flush` is
            // the caller asking for everything encoded so far, which is what
            // Node's `flush()` means.
            Inner::BrC { w, sink } => {
                let Some(w) = w.as_mut() else {
                    return Ok(Vec::new());
                };
                w.write_all(data)
                    .map_err(|e| format!("brotli encode: {e}"))?;
                if !matches!(flush, TDEFLFlush::None) {
                    w.flush().map_err(|e| format!("brotli encode: {e}"))?;
                }
                Ok(take(sink))
            }
            Inner::BrD { w, sink } => {
                let Some(w) = w.as_mut() else {
                    return Ok(Vec::new());
                };
                w.write_all(data).map_err(brotli_error)?;
                Ok(take(sink))
            }
            Inner::Zc { w, sink } => {
                let Some(w) = w.as_mut() else {
                    return Ok(Vec::new());
                };
                w.write_all(data).map_err(zstd_io)?;
                if !matches!(flush, TDEFLFlush::None) {
                    // A zstd flush is its own operation (the `ZSTD_e_flush`
                    // end directive), not an empty write: it ends the current
                    // block so the bytes are decodable up to here.
                    w.flush().map_err(zstd_io)?;
                }
                Ok(take(sink))
            }
            Inner::Zd {
                w,
                sink,
                head,
                started,
            } => {
                let Some(w) = w.as_mut() else {
                    return Ok(Vec::new());
                };
                if !*started {
                    head.extend_from_slice(data);
                    if head.len() < 4 {
                        return Ok(Vec::new());
                    }
                    if !zstd_magic(head) {
                        return Err(zstd_prefix_error());
                    }
                    *started = true;
                    let first = std::mem::take(head);
                    w.write_all(&first).map_err(zstd_io)?;
                    return Ok(take(sink));
                }
                w.write_all(data).map_err(zstd_io)?;
                Ok(take(sink))
            }
        }
    }

    /// The end of the stream: the rest of the deflate output, and the gzip
    /// trailer it was waiting to write. The codec is spent afterwards.
    pub fn finish(&mut self) -> Result<Vec<u8>, Failure> {
        match &mut self.inner {
            Inner::Def { c, gz, started } => {
                let mut out = Vec::new();
                if let Some((crc, len)) = gz.as_ref() {
                    if !*started {
                        *started = true;
                        out.extend_from_slice(&gzip_header());
                    }
                    out.extend(deflate_all(c, &[], TDEFLFlush::Finish)?);
                    out.extend(crc.to_le_bytes());
                    out.extend((*len as u32).to_le_bytes());
                } else {
                    out.extend(deflate_all(c, &[], TDEFLFlush::Finish)?);
                }
                Ok(out)
            }
            Inner::Inf {
                d,
                fmt,
                tail,
                gz,
                crc,
                len,
                done,
                ..
            } => {
                // Everything but the trailer has been fed, so the deflate stream
                // is complete: this call tells the decoder no more input is
                // coming and takes the rest of its output.
                let out = inflate_all(d, *fmt, &[], MZFlush::Finish)?;
                if *gz {
                    *crc = crc32(*crc, &out);
                    *len += out.len() as u64;
                }
                // The trailer, checked the way Node checks it: a wrong checksum
                // is `incorrect data check`, a wrong length `incorrect length
                // check`, and both reach the caller as Z_DATA_ERROR.
                if *gz {
                    let t = std::mem::take(tail);
                    if t.len() == 8 {
                        let want_crc = u32::from_le_bytes([t[0], t[1], t[2], t[3]]);
                        let want_len = u32::from_le_bytes([t[4], t[5], t[6], t[7]]);
                        if want_crc != *crc {
                            return Err("incorrect data check".into());
                        }
                        if want_len != (*len as u32) {
                            return Err("incorrect length check".into());
                        }
                    }
                }
                *done = true;
                Ok(out)
            }
            Inner::BrC { w, sink } => {
                // Dropping the encoder writes the final meta-block, so the last
                // bytes arrive from `drop`, not from `flush`.
                if let Some(mut enc) = w.take() {
                    enc.flush().map_err(|e| format!("brotli encode: {e}"))?;
                    drop(enc);
                }
                Ok(take(sink))
            }
            Inner::BrD { w, sink } => {
                if let Some(mut dec) = w.take() {
                    dec.flush().map_err(brotli_error)?;
                    drop(dec);
                }
                Ok(take(sink))
            }
            Inner::Zc { w, sink } => {
                // `do_finish` writes the frame's last block — and its checksum,
                // when `ZSTD_c_checksumFlag` asked for one — into the sink.
                if let Some(mut enc) = w.take() {
                    enc.do_finish().map_err(zstd_io)?;
                }
                Ok(take(sink))
            }
            Inner::Zd {
                w,
                sink,
                head,
                started,
            } => {
                // Nothing has reached the decoder yet: an empty input is not a
                // frame that ended early, and Node answers it with an empty
                // buffer (`zstdDecompressSync(Buffer.alloc(0))`). Two or three
                // leading bytes are not a frame either, and zstd says so.
                if !*started {
                    if head.len() > 1 {
                        return Err(zstd_prefix_error());
                    }
                    return Ok(take(sink));
                }
                if let Some(mut dec) = w.take() {
                    dec.do_finish().map_err(zstd_io)?;
                }
                Ok(take(sink))
            }
        }
    }
}

/// The ten bytes a gzip member starts with: no name, no comment, no extra
/// field, mtime 0, OS byte 0xFF ("unknown") — the same header `native.rs`
/// writes for its one-shot call, so the two cannot disagree about the container.
fn gzip_header() -> [u8; 10] {
    [0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]
}

/// How many bytes the gzip header at the front of `b` occupies, `None` when `b`
/// does not hold all of it yet. The ten fixed bytes are followed by whichever
/// of the four optional fields the FLG byte names, so the answer depends on the
/// data and the split can fall anywhere — one byte of a chunk at a time.
fn gzip_header_len(b: &[u8]) -> Option<usize> {
    if b.len() < 10 {
        return None;
    }
    if b[0] != 0x1f || b[1] != 0x8b || b[2] != 8 {
        // Not a gzip member: hand it to the inflater unchanged and let it say
        // so, which is the error Node reports for the same bytes.
        return Some(0);
    }
    let flg = b[3];
    let mut i = 10usize;
    if flg & 0x04 != 0 {
        if b.len() < i + 2 {
            return None;
        }
        let xlen = u16::from_le_bytes([b[i], b[i + 1]]) as usize;
        i += 2 + xlen;
        if b.len() < i {
            return None;
        }
    }
    // The name and the comment are both NUL-terminated; the header checksum is
    // two bytes.
    for bit in [0x08u8, 0x10u8] {
        if flg & bit != 0 {
            loop {
                if i >= b.len() {
                    return None;
                }
                let c = b[i];
                i += 1;
                if c == 0 {
                    break;
                }
            }
        }
    }
    if flg & 0x02 != 0 {
        if b.len() < i + 2 {
            return None;
        }
        i += 2;
    }
    Some(i)
}

fn brotli_error(e: std::io::Error) -> String {
    let s = e.to_string();
    // The crate's messages are long and shaped for a log line; Node's code is
    // one phrase, and a caller branches on the code.
    if s.contains("corrupt") || s.contains("invalid") || s.contains("unexpected") {
        "unexpected end of file".to_string()
    } else {
        s
    }
}

/// Push `data` through the compressor until it has all gone in (or, with
/// `Finish`, until the stream ends), collecting everything it produced.
fn deflate_all(c: &mut CompressorOxide, data: &[u8], flush: TDEFLFlush) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(STEP);
    let mut buf = vec![0u8; STEP];
    let mut off = 0usize;
    loop {
        let (status, used, produced) = deflate_step(c, &data[off..], &mut buf, flush);
        off += used;
        out.extend_from_slice(&buf[..produced]);
        match status {
            TDEFLStatus::BadParam => return Err("invalid argument".into()),
            TDEFLStatus::PutBufFailed => return Err("out of memory".into()),
            TDEFLStatus::Done => break,
            TDEFLStatus::Okay => {}
        }
        if used == 0 && produced == 0 {
            break;
        }
    }
    Ok(out)
}

fn inflate_all(
    d: &mut InflateState,
    _fmt: DataFormat,
    data: &[u8],
    flush: MZFlush,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(STEP);
    let mut buf = vec![0u8; STEP];
    let mut off = 0usize;
    loop {
        let res = inflate_step(d, &data[off..], &mut buf, flush);
        off += res.bytes_consumed;
        out.extend_from_slice(&buf[..res.bytes_written]);
        match res.status {
            Ok(MZStatus::StreamEnd) => break,
            Ok(MZStatus::Ok) => {}
            // A preset dictionary is not something a gzip or zlib stream from
            // the wild asks for, and there is none to give it.
            Ok(MZStatus::NeedDict) => return Err("need dictionary".into()),
            // Not an error: the decoder wants more input than this chunk has.
            Err(MZError::Buf) => break,
            Err(MZError::Data) => return Err("invalid distance too far back".into()),
            Err(MZError::Mem) => return Err("out of memory".into()),
            Err(MZError::Param) => return Err("invalid argument".into()),
            Err(_) => return Err("invalid distance too far back".into()),
        }
        if res.bytes_consumed == 0 && res.bytes_written == 0 {
            break;
        }
    }
    Ok(out)
}

// ---- the registry --------------------------------------------------------
//
// The id the JS side holds. Process-wide, because a codec is not tied to a job
// any more than a hash is: `zlibStreamFree` and `finish` are the ways one goes
// away, and job end sweeps whatever is left (`free_all`).

struct Registry {
    next: u32,
    live: HashMap<u32, Codec>,
}

fn registry() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(|| {
        Mutex::new(Registry {
            next: 0,
            live: HashMap::new(),
        })
    })
}

pub fn create(kind: Kind, opts_json: &str) -> Result<u32, Failure> {
    let c = Codec::new(kind, opts_json)?;
    let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
    r.next = r.next.wrapping_add(1);
    let id = r.next;
    r.live.insert(id, c);
    Ok(id)
}

/// The flush kind Node names as a constant (`Z_SYNC_FLUSH`) travels as a string,
/// because that is what the JS side has when it calls.
pub fn write_named(id: u32, data: &[u8], flush: &str) -> Result<Vec<u8>, Failure> {
    let f = match flush {
        "sync" | "partial" => TDEFLFlush::Sync,
        "full" => TDEFLFlush::Full,
        "finish" => TDEFLFlush::Finish,
        _ => TDEFLFlush::None,
    };
    let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
    match r.live.get_mut(&id) {
        Some(c) => c.write(data, f),
        None => Err("zlib: the stream is closed".into()),
    }
}

pub fn finish(id: u32) -> Result<Vec<u8>, Failure> {
    let mut r = registry().lock().unwrap_or_else(|e| e.into_inner());
    match r.live.remove(&id) {
        Some(mut c) => c.finish(),
        None => Err("zlib: the stream is closed".into()),
    }
}

pub fn free(id: u32) {
    if let Ok(mut r) = registry().lock() {
        r.live.remove(&id);
    }
}

/// Job end: a stream a job forgot to close holds an encoder's dictionaries and
/// nothing else, but a process running many jobs in one host would accumulate
/// them one per forgotten stream.
pub fn free_all() {
    if let Ok(mut r) = registry().lock() {
        r.live.clear();
    }
}

// ---- zstd ----------------------------------------------------------------
//
// Node's `zstdCompressSync` and the stream behind `createZstdCompress`. The
// parameters a caller names travel as `params`, keyed by the number of a
// `ZSTD_c_*` constant — the same numbers `zlib.constants` publishes — so this
// half only has to know which of them this zstd can be told.

/// The zstd frame magic (`28 b5 2f fd`, little-endian) and the four skippable
/// frame magics (`50`–`5f 2a 4d 18`). zstd itself takes both, so the check at
/// the front of a decoder does too; anything else is the code Node reports for
/// a stream that is not a Zstd frame at all.
fn zstd_magic(b: &[u8]) -> bool {
    b.len() >= 4
        && ((b[0] == 0x28 && b[1] == 0xb5 && b[2] == 0x2f && b[3] == 0xfd)
            || ((0x50..=0x5f).contains(&b[0]) && b[1] == 0x2a && b[2] == 0x4d && b[3] == 0x18))
}

/// `ZSTD_error_prefix_unknown` is 10 and its sentence is zstd's own
/// `ZSTD_getErrorName` text, which is what Node prints for these bytes.
fn zstd_prefix_error() -> Failure {
    Failure::zstd(
        "ZSTD_error_prefix_unknown",
        10,
        "Unknown frame descriptor",
    )
}

/// A crate `io::Error` as the pair Node reports. The crate keeps zstd's
/// numeric code to itself and hands out the kind, so the number is the one
/// `zstd_errors.h` gives that kind: a stream that ended early is
/// `srcSize_wrong` (72), a damaged frame `corruption_detected` (20), a
/// parameter this build cannot take `parameter_unsupported` (40), and
/// everything else `GENERIC` (1). The sentence is the crate's own.
fn zstd_io(e: std::io::Error) -> Failure {
    let msg = e.to_string();
    match e.kind() {
        std::io::ErrorKind::UnexpectedEof => Failure::zstd("ZSTD_error_srcSize_wrong", 72, msg),
        std::io::ErrorKind::InvalidData => {
            Failure::zstd("ZSTD_error_corruption_detected", 20, msg)
        }
        std::io::ErrorKind::InvalidInput => {
            Failure::zstd("ZSTD_error_parameter_unsupported", 40, msg)
        }
        _ => Failure::zstd("ZSTD_error_GENERIC", 1, msg),
    }
}

/// `ZSTD_CLEVEL_DEFAULT`, which is 3: the level Node compresses at when
/// `params` names none.
fn zstd_level(m: &HashMap<String, f64>) -> i32 {
    match m.get("100") {
        Some(v) => *v as i32,
        None => 3,
    }
}

/// `ZSTD_c_strategy`'s nine values, by the number Node's constants publish.
fn zstd_strategy(n: i64) -> Option<zstd::zstd_safe::Strategy> {
    use zstd::zstd_safe::Strategy as S;
    Some(match n {
        1 => S::ZSTD_fast,
        2 => S::ZSTD_dfast,
        3 => S::ZSTD_greedy,
        4 => S::ZSTD_lazy,
        5 => S::ZSTD_lazy2,
        6 => S::ZSTD_btlazy2,
        7 => S::ZSTD_btopt,
        8 => S::ZSTD_btultra,
        9 => S::ZSTD_btultra2,
        _ => return None,
    })
}

/// Node's `params` object as zstd parameters, in the order the constants are
/// numbered — the level first, then the knobs a level sets, so a caller that
/// named both gets the knob it asked for last and not the preset's default.
/// A number this build has no name for is left out: zstd refuses a parameter
/// it does not know, and a stream that dies on one of the `experimental` ones
/// would be worse than a stream that ignored it.
fn zstd_cparams(m: &HashMap<String, f64>) -> Vec<zstd::zstd_safe::CParameter> {
    use zstd::zstd_safe::CParameter as P;
    let mut keys: Vec<(i32, f64)> = m
        .iter()
        .filter_map(|(k, v)| Some((k.parse::<i32>().ok()?, *v)))
        .collect();
    keys.sort_by_key(|(k, _)| *k);
    let mut out = Vec::new();
    for (k, v) in keys {
        let n = v as i64;
        let flag = n != 0;
        let u = |x: i64| x.clamp(0, u32::MAX as i64) as u32;
        match k {
            // The level, which the encoder is built with.
            100 => {}
            101 => out.push(P::WindowLog(u(n))),
            102 => out.push(P::HashLog(u(n))),
            103 => out.push(P::ChainLog(u(n))),
            104 => out.push(P::SearchLog(u(n))),
            105 => out.push(P::MinMatch(u(n))),
            106 => out.push(P::TargetLength(u(n))),
            107 => {
                if let Some(s) = zstd_strategy(n) {
                    out.push(P::Strategy(s));
                }
            }
            160 => out.push(P::EnableLongDistanceMatching(flag)),
            161 => out.push(P::LdmHashLog(u(n))),
            162 => out.push(P::LdmMinMatch(u(n))),
            163 => out.push(P::LdmBucketSizeLog(u(n))),
            164 => out.push(P::LdmHashRateLog(u(n))),
            200 => out.push(P::ContentSizeFlag(flag)),
            201 => out.push(P::ChecksumFlag(flag)),
            202 => out.push(P::DictIdFlag(flag)),
            400 => out.push(P::NbWorkers(u(n))),
            _ => {}
        }
    }
    out
}
