//! Pure-Rust IBM SPSS System File (`.sav` `$FL2` & `.zsav` `$FL3`) reader and writer.
//!
//! Supports uncompressed (`compression = 0`), SPSS bytecode compression
//! (`compression = 1`), and ZLIB-compressed `.zsav` (`compression = 2`),
//! including Record Types 2, 3, 4, 6, 7 (Subtypes 3, 4, 7, 11, 13, 14, 18, 20,
//! 21, 22), and 999.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use byteorder::{BigEndian, ByteOrder, LittleEndian, ReadBytesExt, WriteBytesExt};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta, Utc};
use encoding_rs::Encoding;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use indexmap::IndexMap;
use ordered_float::OrderedFloat;
use polars::prelude::{Column, DataFrame, DataType, NamedFrom, PlSmallStr, Series, TimeUnit};
use serde::{Deserialize, Serialize};
use stat_core::dataset::{Dataset, DatasetParts, SPSS_EPOCH_OFFSET_SECS};
use stat_core::metadata::{
    validate_mr_set_name, Alignment, DateFormat, MeasureLevel, MissingValues, MultipleResponseSet,
    MultipleResponseType, SplitFileConfig, ValueKey, VariableMetadata, VariableType,
    MAX_STRING_BYTES,
};

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

const MAGIC_SAV: &[u8; 4] = b"$FL2";
const MAGIC_ZSAV: &[u8; 4] = b"$FL3";
const SYSMIS_F64: f64 = -f64::MAX;
const HIGHEST_F64: f64 = f64::MAX;
const DEFAULT_BIAS: f64 = 100.0;
const ZSAV_BLOCK_SIZE: usize = 0x003F_F000;

/// Compression mode used when writing `.sav` / `.zsav` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SavCompression {
    /// Uncompressed `.sav` (`$FL2`, compression = 0).
    None,
    /// SPSS bytecode compression `.sav` (`$FL2`, compression = 1).
    #[default]
    Bytecode,
    /// ZLIB-compressed `.zsav` (`$FL3`, compression = 2).
    Zlib,
}

/// Options for writing `.sav` / `.zsav` files.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SavWriteOptions {
    /// Compression mode.
    pub compression: SavCompression,
    /// Export only cases selected by `Dataset::filter_variable`.
    pub apply_filter: bool,
}

// ---------------------------------------------------------------------------
// Endianness helpers
// ---------------------------------------------------------------------------

trait EndianOps {
    fn read_i32<R: Read>(r: &mut R) -> std::io::Result<i32>;
    fn read_i64<R: Read>(r: &mut R) -> std::io::Result<i64>;
    fn read_f64<R: Read>(r: &mut R) -> std::io::Result<f64>;
    fn f64_from_bytes(b: &[u8; 8]) -> f64;
}

struct Le;
struct Be;

impl EndianOps for Le {
    fn read_i32<R: Read>(r: &mut R) -> std::io::Result<i32> {
        r.read_i32::<LittleEndian>()
    }
    fn read_i64<R: Read>(r: &mut R) -> std::io::Result<i64> {
        r.read_i64::<LittleEndian>()
    }
    fn read_f64<R: Read>(r: &mut R) -> std::io::Result<f64> {
        r.read_f64::<LittleEndian>()
    }
    fn f64_from_bytes(b: &[u8; 8]) -> f64 {
        LittleEndian::read_f64(b)
    }
}

impl EndianOps for Be {
    fn read_i32<R: Read>(r: &mut R) -> std::io::Result<i32> {
        r.read_i32::<BigEndian>()
    }
    fn read_i64<R: Read>(r: &mut R) -> std::io::Result<i64> {
        r.read_i64::<BigEndian>()
    }
    fn read_f64<R: Read>(r: &mut R) -> std::io::Result<f64> {
        r.read_f64::<BigEndian>()
    }
    fn f64_from_bytes(b: &[u8; 8]) -> f64 {
        BigEndian::read_f64(b)
    }
}

fn dyn_read_i32<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<i32> {
    if is_le {
        Le::read_i32(r)
    } else {
        Be::read_i32(r)
    }
}

fn dyn_read_i64<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<i64> {
    if is_le {
        Le::read_i64(r)
    } else {
        Be::read_i64(r)
    }
}

fn dyn_read_f64<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<f64> {
    if is_le {
        Le::read_f64(r)
    } else {
        Be::read_f64(r)
    }
}

fn dyn_f64_from_bytes(b: &[u8; 8], is_le: bool) -> f64 {
    if is_le {
        Le::f64_from_bytes(b)
    } else {
        Be::f64_from_bytes(b)
    }
}

fn sav_err(detail: impl Into<String>) -> IoError {
    IoError::CorruptedFile {
        format: "SAV".into(),
        detail: detail.into(),
    }
}

// ---------------------------------------------------------------------------
// SPSS format code <-> VariableType mapping
// ---------------------------------------------------------------------------

fn pack_format(type_code: u8, width: u32, decimals: u8) -> i32 {
    let w = width.min(255);
    ((i32::from(type_code)) << 16) | ((w as i32) << 8) | i32::from(decimals)
}

fn unpack_format(code: i32) -> (u8, u32, u8) {
    let decimals = (code & 0xFF) as u8;
    let width = ((code >> 8) & 0xFF) as u32;
    let type_code = ((code >> 16) & 0xFF) as u8;
    (type_code, width, decimals)
}

fn format_code_to_var_type(type_code: u8, raw_width: usize) -> VariableType {
    match type_code {
        1 => VariableType::String {
            max_bytes: raw_width.clamp(1, MAX_STRING_BYTES),
        },
        2 => VariableType::Dollar,
        3 => VariableType::Comma,
        4 => VariableType::Dot,
        16 => VariableType::RestrictedNumeric,
        17 => VariableType::Scientific,
        20 => VariableType::Date {
            format: DateFormat::DdMmmYyyy,
        },
        21 => VariableType::Date {
            format: DateFormat::TimeHhMmSs,
        },
        22 => VariableType::Date {
            format: DateFormat::DateTimeDdMmmYyyyHhMmSs,
        },
        23 => VariableType::Date {
            format: DateFormat::MmDdYyyy,
        },
        28 => VariableType::Date {
            format: DateFormat::MonthYear,
        },
        29 => VariableType::Date {
            format: DateFormat::QuarterYear,
        },
        30 => VariableType::Date {
            format: DateFormat::WeekYear,
        },
        33..=37 => VariableType::CustomCurrency { id: type_code - 32 },
        38 => VariableType::Date {
            format: DateFormat::DdMmYyyy,
        },
        39 => VariableType::Date {
            format: DateFormat::YyyyMmDd,
        },
        _ => VariableType::Numeric,
    }
}

fn var_type_to_format_code(vt: &VariableType) -> u8 {
    match vt {
        VariableType::Numeric => 5,
        VariableType::Comma => 3,
        VariableType::Dot => 4,
        VariableType::Scientific => 17,
        VariableType::Dollar => 2,
        VariableType::CustomCurrency { id } => 32 + id.clamp(&1, &5),
        VariableType::String { .. } => 1,
        VariableType::RestrictedNumeric => 16,
        VariableType::Date { format } => match format {
            DateFormat::DdMmmYyyy => 20,
            DateFormat::MmDdYyyy => 23,
            DateFormat::YyyyMmDd | DateFormat::IsoDate => 39,
            DateFormat::DdMmYyyy => 38,
            DateFormat::IsoDateTime | DateFormat::DateTimeDdMmmYyyyHhMmSs => 22,
            DateFormat::TimeHhMmSs => 21,
            DateFormat::QuarterYear => 29,
            DateFormat::MonthYear => 28,
            DateFormat::WeekYear => 30,
        },
    }
}

// ---------------------------------------------------------------------------
// Internal dictionary representations
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct SavVarSlot {
    short_name: String,
    long_name: String,
    type_code: i32,
    label: Option<String>,
    print_format: i32,
    n_missing: i32,
    missing_raw: Vec<[u8; 8]>,
    slot_count: usize,
    measure: MeasureLevel,
    display_columns: u32,
    align: Alignment,
    value_labels: Vec<(ValueKey, String)>,
    custom_attributes: IndexMap<String, String>,
}

fn decode_bytes(bytes: &[u8], encoding: &'static Encoding) -> String {
    let (cow, _, _) = encoding.decode(bytes);
    cow.into_owned()
}

fn encode_string(s: &str, encoding: &'static Encoding) -> Vec<u8> {
    let (cow, _, _) = encoding.encode(s);
    cow.into_owned()
}

fn write_padded_string<W: Write>(w: &mut W, bytes: &[u8]) -> IoResult<()> {
    w.write_all(bytes)?;
    let pad = (4 - (bytes.len() % 4)) % 4;
    if pad > 0 {
        w.write_all(&[0u8; 4][..pad])?;
    }
    Ok(())
}

fn is_sysmis(val: f64, sysmis_threshold: f64) -> bool {
    !val.is_finite() || val <= sysmis_threshold || val <= -1.797693134862315e308
}

// ---------------------------------------------------------------------------
// Bytecode stream decoder & encoder
// ---------------------------------------------------------------------------

struct BytecodeReader<R: Read> {
    inner: R,
    is_le: bool,
    bias: f64,
    sysmis_threshold: f64,
    ctrl: [u8; 8],
    ctrl_pos: usize,
    eof: bool,
}

impl<R: Read> BytecodeReader<R> {
    fn new(inner: R, is_le: bool, bias: f64, sysmis_threshold: f64) -> Self {
        Self {
            inner,
            is_le,
            bias,
            sysmis_threshold,
            ctrl: [0u8; 8],
            ctrl_pos: 8,
            eof: false,
        }
    }

    fn next_code(&mut self) -> IoResult<Option<u8>> {
        if self.eof {
            return Ok(None);
        }
        loop {
            if self.ctrl_pos >= 8 {
                match self.inner.read_exact(&mut self.ctrl) {
                    Ok(()) => self.ctrl_pos = 0,
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                        self.eof = true;
                        return Ok(None);
                    }
                    Err(e) => return Err(IoError::Io(e)),
                }
            }
            let code = self.ctrl[self.ctrl_pos];
            self.ctrl_pos += 1;
            match code {
                0 => continue,
                252 => {
                    self.eof = true;
                    return Ok(None);
                }
                other => return Ok(Some(other)),
            }
        }
    }

    fn read_numeric_slot(&mut self) -> IoResult<Option<Option<f64>>> {
        let Some(code) = self.next_code()? else {
            return Ok(None);
        };
        match code {
            1..=251 => Ok(Some(Some(f64::from(code) - self.bias))),
            253 => {
                let mut buf = [0u8; 8];
                self.inner.read_exact(&mut buf)?;
                let v = dyn_f64_from_bytes(&buf, self.is_le);
                if is_sysmis(v, self.sysmis_threshold) {
                    Ok(Some(None))
                } else {
                    Ok(Some(Some(v)))
                }
            }
            255 => Ok(Some(None)),
            254 => Ok(Some(Some(dyn_f64_from_bytes(b"        ", self.is_le)))),
            _ => Err(sav_err(format!("unexpected bytecode opcode {code}"))),
        }
    }

    fn read_string_slot(&mut self) -> IoResult<Option<[u8; 8]>> {
        let Some(code) = self.next_code()? else {
            return Ok(None);
        };
        match code {
            253 => {
                let mut buf = [0u8; 8];
                self.inner.read_exact(&mut buf)?;
                Ok(Some(buf))
            }
            254 => Ok(Some(*b"        ")),
            255 => Ok(Some(*b"        ")),
            c => Err(sav_err(format!(
                "invalid bytecode opcode {c} inside string variable"
            ))),
        }
    }
}

struct BytecodeWriter<W: Write> {
    inner: W,
    bias: f64,
    ctrl: [u8; 8],
    ctrl_len: usize,
    literals: Vec<[u8; 8]>,
}

impl<W: Write> BytecodeWriter<W> {
    fn new(inner: W, bias: f64) -> Self {
        Self {
            inner,
            bias,
            ctrl: [0u8; 8],
            ctrl_len: 0,
            literals: Vec::with_capacity(8),
        }
    }

    fn flush_block(&mut self) -> IoResult<()> {
        if self.ctrl_len == 0 {
            return Ok(());
        }
        self.inner.write_all(&self.ctrl)?;
        for lit in &self.literals {
            self.inner.write_all(lit)?;
        }
        self.ctrl = [0u8; 8];
        self.ctrl_len = 0;
        self.literals.clear();
        Ok(())
    }

    fn push_code(&mut self, code: u8, literal: Option<[u8; 8]>) -> IoResult<()> {
        self.ctrl[self.ctrl_len] = code;
        self.ctrl_len += 1;
        if let Some(lit) = literal {
            self.literals.push(lit);
        }
        if self.ctrl_len == 8 {
            self.flush_block()?;
        }
        Ok(())
    }

    fn write_numeric(&mut self, val: Option<f64>) -> IoResult<()> {
        match val {
            None => self.push_code(255, None),
            Some(v) if !v.is_finite() => self.push_code(255, None),
            Some(v) => {
                let shifted = v + self.bias;
                if (1.0..=251.0).contains(&shifted)
                    && shifted.fract() == 0.0
                    && (shifted as u8 as f64 - self.bias - v).abs() == 0.0
                {
                    self.push_code(shifted as u8, None)
                } else {
                    let mut buf = [0u8; 8];
                    LittleEndian::write_f64(&mut buf, v);
                    self.push_code(253, Some(buf))
                }
            }
        }
    }

    fn write_string_slot(&mut self, chunk: [u8; 8]) -> IoResult<()> {
        if chunk == *b"        " {
            self.push_code(254, None)
        } else {
            self.push_code(253, Some(chunk))
        }
    }

    fn finish(mut self) -> IoResult<W> {
        if self.ctrl_len > 0 {
            self.push_code(252, None)?;
            self.flush_block()?;
        } else {
            self.ctrl[0] = 252;
            self.ctrl_len = 1;
            self.flush_block()?;
        }
        Ok(self.inner)
    }
}

// ---------------------------------------------------------------------------
// Parsing Subtypes 7, 13, 14, 18, 21, 22
// ---------------------------------------------------------------------------

fn parse_subtype_13(payload: &[u8], encoding: &'static Encoding) -> HashMap<String, String> {
    let text = decode_bytes(payload, encoding);
    let mut map = HashMap::new();
    for pair in text.split('\t') {
        let pair = pair.trim_matches('\0').trim();
        if let Some((short, long)) = pair.split_once('=') {
            map.insert(short.trim().to_string(), long.trim().to_string());
        }
    }
    map
}

fn parse_subtype_14(payload: &[u8], encoding: &'static Encoding) -> Vec<(String, usize)> {
    let text = decode_bytes(payload, encoding);
    let mut out = Vec::new();
    for pair in text.split('\t') {
        let pair = pair.trim_matches('\0').trim();
        if let Some((short, len_s)) = pair.split_once('=') {
            if let Ok(len) = len_s.trim().parse::<usize>() {
                out.push((short.trim().to_string(), len));
            }
        }
    }
    out
}

fn parse_counted_token(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    let (len_str, after_len) = s.split_once(' ')?;
    let len: usize = len_str.parse().ok()?;
    if after_len.len() < len {
        return None;
    }
    let val = after_len[..len].to_string();
    let rem = after_len[len..].trim_start();
    Some((val, rem))
}

fn parse_subtype_7(
    payload: &[u8],
    encoding: &'static Encoding,
    short_to_long: &HashMap<String, String>,
) -> IndexMap<String, MultipleResponseSet> {
    let text = decode_bytes(payload, encoding);
    let mut sets = IndexMap::new();

    for raw_line in text.lines() {
        let line = raw_line.trim_matches('\0').trim();
        if line.is_empty() {
            continue;
        }
        let Some((name_part, rest)) = line.split_once('=') else {
            continue;
        };
        let name = name_part.trim().to_string();
        if validate_mr_set_name(&name).is_err() {
            continue;
        }

        let mut chars = rest.chars();
        let kind = chars.next();
        let tail = chars.as_str().trim_start();

        let (set_type, label, vars_str) = match kind {
            Some('D') | Some('E') => {
                let Some((counted_raw, after_counted)) = parse_counted_token(tail) else {
                    continue;
                };
                let counted_value = match counted_raw.parse::<f64>() {
                    Ok(v) if v.is_finite() => ValueKey::num(v),
                    _ => ValueKey::String(counted_raw),
                };
                let Some((lbl, after_lbl)) = parse_counted_token(after_counted) else {
                    continue;
                };
                let label = if lbl.is_empty() { None } else { Some(lbl) };
                (
                    MultipleResponseType::Dichotomy { counted_value },
                    label,
                    after_lbl,
                )
            }
            Some('C') => {
                let Some((lbl, after_lbl)) = parse_counted_token(tail) else {
                    continue;
                };
                let label = if lbl.is_empty() { None } else { Some(lbl) };
                (
                    MultipleResponseType::Category {
                        min: None,
                        max: None,
                    },
                    label,
                    after_lbl,
                )
            }
            _ => continue,
        };

        let variables: Vec<String> = vars_str
            .split_whitespace()
            .map(|v| {
                short_to_long
                    .get(v)
                    .cloned()
                    .unwrap_or_else(|| v.to_string())
            })
            .collect();

        let set = MultipleResponseSet {
            name: name.clone(),
            label,
            set_type,
            variables,
        };
        if set.validate().is_ok() {
            sets.insert(name, set);
        }
    }
    sets
}

fn parse_subtype_18(
    payload: &[u8],
    encoding: &'static Encoding,
) -> (
    IndexMap<String, String>,
    HashMap<String, IndexMap<String, String>>,
) {
    let text = decode_bytes(payload, encoding);
    let mut file_attrs = IndexMap::new();
    let mut var_attrs: HashMap<String, IndexMap<String, String>> = HashMap::new();

    for entry in text.split('/') {
        let entry = entry.trim_matches('\0').trim();
        if entry.is_empty() {
            continue;
        }
        let Some((target, body)) = entry.split_once('(') else {
            continue;
        };
        let target = target.trim();
        let body = body.trim_end_matches(')');
        let mut attrs = IndexMap::new();
        for line in body.lines() {
            let line = line.trim();
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().trim_start_matches('@').to_string();
                let val = v.trim().trim_matches('\'').replace("''", "'");
                attrs.insert(key, val);
            }
        }
        if target == "$@Role" || target == "$file" {
            file_attrs.extend(attrs);
        } else {
            var_attrs
                .entry(target.to_string())
                .or_default()
                .extend(attrs);
        }
    }
    (file_attrs, var_attrs)
}

fn parse_subtype_21(
    payload: &[u8],
    is_le: bool,
    encoding: &'static Encoding,
) -> HashMap<String, Vec<(ValueKey, String)>> {
    let mut map: HashMap<String, Vec<(ValueKey, String)>> = HashMap::new();
    let mut cur = Cursor::new(payload);
    let total = payload.len() as u64;

    while cur.position() + 4 <= total {
        let Ok(name_len) = dyn_read_i32(&mut cur, is_le) else {
            break;
        };
        if name_len <= 0 || cur.position() + (name_len as u64) + 8 > total {
            break;
        }
        let mut name_buf = vec![0u8; name_len as usize];
        if cur.read_exact(&mut name_buf).is_err() {
            break;
        }
        let var_name = decode_bytes(&name_buf, encoding);
        let Ok(_var_width) = dyn_read_i32(&mut cur, is_le) else {
            break;
        };
        let Ok(n_labels) = dyn_read_i32(&mut cur, is_le) else {
            break;
        };
        let mut entries = Vec::new();
        for _ in 0..n_labels.max(0) {
            let Ok(v_len) = dyn_read_i32(&mut cur, is_le) else {
                break;
            };
            if v_len < 0 {
                break;
            }
            let mut v_buf = vec![0u8; v_len as usize];
            if cur.read_exact(&mut v_buf).is_err() {
                break;
            }
            let Ok(l_len) = dyn_read_i32(&mut cur, is_le) else {
                break;
            };
            if l_len < 0 {
                break;
            }
            let mut l_buf = vec![0u8; l_len as usize];
            if cur.read_exact(&mut l_buf).is_err() {
                break;
            }
            let val = decode_bytes(&v_buf, encoding)
                .trim_end_matches(' ')
                .to_string();
            let lbl = decode_bytes(&l_buf, encoding);
            entries.push((ValueKey::String(val), lbl));
        }
        map.insert(var_name, entries);
    }
    map
}

fn parse_subtype_22(
    payload: &[u8],
    is_le: bool,
    encoding: &'static Encoding,
) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let mut cur = Cursor::new(payload);
    let total = payload.len() as u64;

    while cur.position() + 8 <= total {
        let Ok(name_len) = dyn_read_i32(&mut cur, is_le) else {
            break;
        };
        if name_len <= 0 || cur.position() + (name_len as u64) + 1 > total {
            break;
        }
        let mut name_buf = vec![0u8; name_len as usize];
        if cur.read_exact(&mut name_buf).is_err() {
            break;
        }
        let var_name = decode_bytes(&name_buf, encoding);
        let Ok(n_missing) = cur.read_u8() else {
            break;
        };
        let mut vals = Vec::new();
        for _ in 0..n_missing {
            let Ok(v_len) = dyn_read_i32(&mut cur, is_le) else {
                break;
            };
            if v_len < 0 {
                break;
            }
            let mut v_buf = vec![0u8; v_len as usize];
            if cur.read_exact(&mut v_buf).is_err() {
                break;
            }
            vals.push(
                decode_bytes(&v_buf, encoding)
                    .trim_end_matches(' ')
                    .to_string(),
            );
        }
        map.insert(var_name, vals);
    }
    map
}

// ---------------------------------------------------------------------------
// SPSS .sav / .zsav Reader
// ---------------------------------------------------------------------------

/// Reads an IBM SPSS `.sav` (`$FL2`) or `.zsav` (`$FL3`) file into a [`Dataset`].
pub fn read_sav(path: impl AsRef<Path>, dataset_name: Option<&str>) -> IoResult<Dataset> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let mut r = BufReader::new(file);

    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    let is_zsav = match &magic {
        MAGIC_SAV => false,
        MAGIC_ZSAV => true,
        _ => {
            return Err(sav_err(format!(
                "invalid magic bytes {:?}, expected $FL2 or $FL3",
                String::from_utf8_lossy(&magic)
            )))
        }
    };

    let mut prod_name = [0u8; 60];
    r.read_exact(&mut prod_name)?;

    let mut layout_bytes = [0u8; 4];
    r.read_exact(&mut layout_bytes)?;
    let layout_le = LittleEndian::read_i32(&layout_bytes);
    let layout_be = BigEndian::read_i32(&layout_bytes);
    let is_le = if layout_le == 2 || layout_le == 3 {
        true
    } else if layout_be == 2 || layout_be == 3 {
        false
    } else {
        return Err(sav_err(format!("unsupported layout_code {layout_le}")));
    };

    let nominal_case_size = dyn_read_i32(&mut r, is_le)?;
    if nominal_case_size < 0 {
        return Err(sav_err("negative nominal_case_size"));
    }
    let compression = dyn_read_i32(&mut r, is_le)?;
    let weight_index = dyn_read_i32(&mut r, is_le)?;
    let ncases = dyn_read_i32(&mut r, is_le)?;
    let bias = dyn_read_f64(&mut r, is_le)?;

    let mut creation_date = [0u8; 9];
    r.read_exact(&mut creation_date)?;
    let mut creation_time = [0u8; 8];
    r.read_exact(&mut creation_time)?;
    let mut file_label_raw = [0u8; 64];
    r.read_exact(&mut file_label_raw)?;
    let mut padding = [0u8; 3];
    r.read_exact(&mut padding)?;

    // Collect raw dictionary records first so Subtype 20 (character encoding) can decode everything properly.
    let mut vars: Vec<SavVarSlot> = Vec::new();
    // Map 1-based Record Type 2 slot index -> index in `vars`
    let mut slot_to_var_idx: Vec<Option<usize>> = Vec::new();

    struct RawValueLabelBlock {
        entries: Vec<([u8; 8], Vec<u8>)>,
        slot_indices: Vec<i32>,
    }
    let mut raw_val_labels: Vec<RawValueLabelBlock> = Vec::new();
    let mut raw_var_labels: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut raw_short_names: Vec<(usize, [u8; 8])> = Vec::new();
    let mut raw_docs: Vec<Vec<u8>> = Vec::new();

    let mut sysmis_threshold = -1.797693134862315e308f64;
    let mut highest_threshold = 1.797693134862315e308f64;
    let mut lowest_threshold = -1.797693134862315e308f64;

    let mut sub7_payloads: Vec<Vec<u8>> = Vec::new();
    let mut sub11_payload: Option<Vec<u8>> = None;
    let mut sub13_payload: Option<Vec<u8>> = None;
    let mut sub14_payload: Option<Vec<u8>> = None;
    let mut sub18_payloads: Vec<Vec<u8>> = Vec::new();
    let mut sub20_encoding: Option<String> = None;
    let mut sub21_payloads: Vec<Vec<u8>> = Vec::new();
    let mut sub22_payloads: Vec<Vec<u8>> = Vec::new();

    loop {
        let rec_type = dyn_read_i32(&mut r, is_le)?;
        match rec_type {
            2 => {
                let type_code = dyn_read_i32(&mut r, is_le)?;
                let has_var_label = dyn_read_i32(&mut r, is_le)?;
                let n_missing = dyn_read_i32(&mut r, is_le)?;
                let print_format = dyn_read_i32(&mut r, is_le)?;
                let _write_format = dyn_read_i32(&mut r, is_le)?;
                let mut name_buf = [0u8; 8];
                r.read_exact(&mut name_buf)?;

                let var_label_bytes = if has_var_label == 1 {
                    let lbl_len = dyn_read_i32(&mut r, is_le)?;
                    if lbl_len < 0 {
                        return Err(sav_err("negative variable label length"));
                    }
                    let mut buf = vec![0u8; lbl_len as usize];
                    r.read_exact(&mut buf)?;
                    let pad = (4 - ((lbl_len as usize) % 4)) % 4;
                    if pad > 0 {
                        let mut p = [0u8; 4];
                        r.read_exact(&mut p[..pad])?;
                    }
                    Some(buf)
                } else {
                    None
                };

                let missing_count = n_missing.unsigned_abs() as usize;
                let mut missing_raw = Vec::with_capacity(missing_count);
                for _ in 0..missing_count {
                    let mut mbuf = [0u8; 8];
                    r.read_exact(&mut mbuf)?;
                    missing_raw.push(mbuf);
                }

                if type_code == -1 {
                    slot_to_var_idx.push(None);
                } else {
                    let slot_count = if type_code == 0 {
                        1
                    } else {
                        (type_code as usize).div_ceil(8)
                    };
                    let idx = vars.len();
                    slot_to_var_idx.push(Some(idx));
                    raw_short_names.push((idx, name_buf));
                    if let Some(b) = var_label_bytes {
                        raw_var_labels.push((idx, b));
                    }
                    vars.push(SavVarSlot {
                        short_name: String::new(),
                        long_name: String::new(),
                        type_code,
                        label: None,
                        print_format,
                        n_missing,
                        missing_raw,
                        slot_count,
                        measure: MeasureLevel::Unknown,
                        display_columns: 8,
                        align: if type_code == 0 {
                            Alignment::Right
                        } else {
                            Alignment::Left
                        },
                        value_labels: Vec::new(),
                        custom_attributes: IndexMap::new(),
                    });
                }
            }
            3 => {
                let count = dyn_read_i32(&mut r, is_le)?;
                if count < 0 {
                    return Err(sav_err("negative value label count"));
                }
                let mut entries = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    let mut val_buf = [0u8; 8];
                    r.read_exact(&mut val_buf)?;
                    let lbl_len = r.read_u8()? as usize;
                    let mut lbl_buf = vec![0u8; lbl_len];
                    r.read_exact(&mut lbl_buf)?;
                    let total = 1 + lbl_len;
                    let pad = (8 - (total % 8)) % 8;
                    if pad > 0 {
                        let mut p = [0u8; 8];
                        r.read_exact(&mut p[..pad])?;
                    }
                    entries.push((val_buf, lbl_buf));
                }
                let next_type = dyn_read_i32(&mut r, is_le)?;
                if next_type != 4 {
                    return Err(sav_err(format!(
                        "expected record type 4 after type 3, found {next_type}"
                    )));
                }
                let n_vars = dyn_read_i32(&mut r, is_le)?;
                if n_vars < 0 {
                    return Err(sav_err("negative type 4 variable count"));
                }
                let mut slot_indices = Vec::with_capacity(n_vars as usize);
                for _ in 0..n_vars {
                    slot_indices.push(dyn_read_i32(&mut r, is_le)?);
                }
                raw_val_labels.push(RawValueLabelBlock {
                    entries,
                    slot_indices,
                });
            }
            6 => {
                let n_lines = dyn_read_i32(&mut r, is_le)?;
                if n_lines < 0 {
                    return Err(sav_err("negative document line count"));
                }
                for _ in 0..n_lines {
                    let mut line = [0u8; 80];
                    r.read_exact(&mut line)?;
                    raw_docs.push(line.to_vec());
                }
            }
            7 => {
                let subtype = dyn_read_i32(&mut r, is_le)?;
                let size = dyn_read_i32(&mut r, is_le)?;
                let count = dyn_read_i32(&mut r, is_le)?;
                if size < 0 || count < 0 {
                    return Err(sav_err("negative record 7 size/count"));
                }
                let total_bytes = (size as usize)
                    .checked_mul(count as usize)
                    .ok_or_else(|| sav_err("record 7 payload overflow"))?;
                let mut payload = vec![0u8; total_bytes];
                r.read_exact(&mut payload)?;

                match subtype {
                    3 if size == 4 && count >= 8 => {
                        let char_code = if is_le {
                            LittleEndian::read_i32(&payload[28..32])
                        } else {
                            BigEndian::read_i32(&payload[28..32])
                        };
                        if char_code == 65001 && sub20_encoding.is_none() {
                            sub20_encoding = Some("UTF-8".into());
                        }
                    }
                    4 if size == 8 && count >= 3 => {
                        let mut cur = Cursor::new(&payload);
                        let sysmis = dyn_read_f64(&mut cur, is_le)?;
                        let highest = dyn_read_f64(&mut cur, is_le)?;
                        let lowest = dyn_read_f64(&mut cur, is_le)?;
                        if sysmis.is_finite() && sysmis < -1e300 {
                            sysmis_threshold = sysmis;
                        }
                        if highest.is_finite() && highest > 1e300 {
                            highest_threshold = highest;
                        }
                        if lowest.is_finite() && lowest < -1e300 {
                            lowest_threshold = lowest;
                        }
                    }
                    7 => sub7_payloads.push(payload),
                    11 => sub11_payload = Some(payload),
                    13 => sub13_payload = Some(payload),
                    14 => sub14_payload = Some(payload),
                    18 => sub18_payloads.push(payload),
                    20 => {
                        let enc = String::from_utf8_lossy(&payload)
                            .trim_matches('\0')
                            .trim()
                            .to_string();
                        if !enc.is_empty() {
                            sub20_encoding = Some(enc);
                        }
                    }
                    21 => sub21_payloads.push(payload),
                    22 => sub22_payloads.push(payload),
                    _ => {} // Ignore unknown subtypes gracefully.
                }
            }
            999 => {
                let _filler = dyn_read_i32(&mut r, is_le)?;
                break;
            }
            other => {
                return Err(sav_err(format!("unexpected record type {other}")));
            }
        }
    }

    let encoding: &'static Encoding = sub20_encoding
        .as_deref()
        .and_then(|label| Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);

    // Apply short names & labels with resolved encoding.
    for (idx, name_buf) in raw_short_names {
        vars[idx].short_name = decode_bytes(&name_buf, encoding).trim().to_string();
    }
    for (idx, lbl_buf) in raw_var_labels {
        vars[idx].label = Some(decode_bytes(&lbl_buf, encoding));
    }

    // Apply Subtype 13 (Long Variable Names).
    let short_to_long = match &sub13_payload {
        Some(p) => parse_subtype_13(p, encoding),
        None => HashMap::new(),
    };
    for v in &mut vars {
        v.long_name = short_to_long
            .get(&v.short_name)
            .cloned()
            .unwrap_or_else(|| v.short_name.clone());
    }

    // Apply Subtype 11 (Variable Display Parameters).
    if let Some(p) = &sub11_payload {
        let mut cur = Cursor::new(p);
        for v in &mut vars {
            if cur.position() + 12 > p.len() as u64 {
                break;
            }
            let measure = dyn_read_i32(&mut cur, is_le)?;
            let cols = dyn_read_i32(&mut cur, is_le)?;
            let align = dyn_read_i32(&mut cur, is_le)?;
            v.measure = match measure {
                1 => MeasureLevel::Nominal,
                2 => MeasureLevel::Ordinal,
                3 => MeasureLevel::Scale,
                _ => MeasureLevel::Unknown,
            };
            if cols > 0 {
                v.display_columns = cols as u32;
            }
            v.align = match align {
                0 => Alignment::Left,
                2 => Alignment::Center,
                _ => Alignment::Right,
            };
        }
    }

    // Apply Value Labels (Type 3/4).
    for block in raw_val_labels {
        for &slot_idx in &block.slot_indices {
            if slot_idx <= 0 {
                continue;
            }
            let Some(Some(var_idx)) = slot_to_var_idx.get((slot_idx - 1) as usize).copied() else {
                continue;
            };
            let is_str = vars[var_idx].type_code > 0;
            for (val_buf, lbl_buf) in &block.entries {
                let label = decode_bytes(lbl_buf, encoding);
                let key = if is_str {
                    let s = decode_bytes(val_buf, encoding)
                        .trim_end_matches(' ')
                        .to_string();
                    ValueKey::String(s)
                } else {
                    let v = dyn_f64_from_bytes(val_buf, is_le);
                    ValueKey::num(v)
                };
                vars[var_idx].value_labels.push((key, label));
            }
        }
    }

    // Apply Subtype 21 (Long String Value Labels) & Subtype 22 (Long String Missing Values).
    let mut long_str_val_labels: HashMap<String, Vec<(ValueKey, String)>> = HashMap::new();
    for p in &sub21_payloads {
        long_str_val_labels.extend(parse_subtype_21(p, is_le, encoding));
    }
    let mut long_str_missing: HashMap<String, Vec<String>> = HashMap::new();
    for p in &sub22_payloads {
        long_str_missing.extend(parse_subtype_22(p, is_le, encoding));
    }

    // Apply Subtype 18 (Custom Attributes).
    let mut custom_attributes = IndexMap::new();
    for p in &sub18_payloads {
        let (f_attrs, v_attrs) = parse_subtype_18(p, encoding);
        custom_attributes.extend(f_attrs);
        for v in &mut vars {
            if let Some(attrs) = v_attrs
                .get(&v.long_name)
                .or_else(|| v_attrs.get(&v.short_name))
            {
                v.custom_attributes.extend(attrs.clone());
            }
        }
    }

    let file_label = decode_bytes(&file_label_raw, encoding).trim().to_string();
    if !file_label.is_empty() {
        custom_attributes.insert("file_label".into(), file_label);
    }
    if !raw_docs.is_empty() {
        let doc_text = raw_docs
            .iter()
            .map(|l| {
                decode_bytes(l, encoding)
                    .trim_end_matches([' ', '\0'])
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !doc_text.is_empty() {
            custom_attributes.insert("documents".into(), doc_text);
        }
    }

    // Resolve Very Long String segment grouping (Subtype 14).
    let vls_entries = match &sub14_payload {
        Some(p) => parse_subtype_14(p, encoding),
        None => Vec::new(),
    };
    let vls_map: HashMap<String, usize> = vls_entries.into_iter().collect();

    // Logical variables merge very-long-string segments into a single logical variable.
    struct LogicalVar {
        slot_indices: Vec<usize>,
        total_string_len: Option<usize>,
    }

    let mut logical_vars: Vec<LogicalVar> = Vec::new();
    let mut i = 0usize;
    while i < vars.len() {
        if let Some(&total_len) = vls_map.get(&vars[i].short_name) {
            if total_len > 255 {
                let n_segs = total_len.div_ceil(252);
                let end = (i + n_segs).min(vars.len());
                logical_vars.push(LogicalVar {
                    slot_indices: (i..end).collect(),
                    total_string_len: Some(total_len),
                });
                i = end;
                continue;
            }
        }
        logical_vars.push(LogicalVar {
            slot_indices: vec![i],
            total_string_len: None,
        });
        i += 1;
    }

    // Read data section into slot-major or row-major buffers.
    let total_slots: usize = vars.iter().map(|v| v.slot_count).sum();
    let expected_cases = if ncases >= 0 {
        Some(ncases as usize)
    } else {
        None
    };

    // Prepare flat column storage per SavVarSlot.
    let mut num_cols: Vec<Vec<Option<f64>>> = vars.iter().map(|_| Vec::new()).collect();
    let mut str_cols: Vec<Vec<Vec<u8>>> = vars.iter().map(|_| Vec::new()).collect();

    // Helper closure to decode a stream of uncompressed or bytecode-compressed cases.
    let decode_bytecode_stream = |reader: Box<dyn Read>,
                                  num_cols: &mut Vec<Vec<Option<f64>>>,
                                  str_cols: &mut Vec<Vec<Vec<u8>>>|
     -> IoResult<()> {
        if compression == 0 {
            let mut r = reader;
            let mut case_idx = 0usize;
            loop {
                if expected_cases.is_some_and(|n| case_idx >= n) {
                    break;
                }
                if total_slots == 0 {
                    break;
                }
                let mut first_buf = [0u8; 8];
                match r.read_exact(&mut first_buf) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(e) => return Err(IoError::Io(e)),
                }

                let mut slot_pos = 0usize;
                for (vi, var) in vars.iter().enumerate() {
                    if var.type_code == 0 {
                        let buf = if slot_pos == 0 {
                            first_buf
                        } else {
                            let mut b = [0u8; 8];
                            r.read_exact(&mut b)?;
                            b
                        };
                        slot_pos += 1;
                        let v = dyn_f64_from_bytes(&buf, is_le);
                        num_cols[vi].push(if is_sysmis(v, sysmis_threshold) {
                            None
                        } else {
                            Some(v)
                        });
                    } else {
                        let mut bytes = Vec::with_capacity(var.slot_count * 8);
                        for _ in 0..var.slot_count {
                            let buf = if slot_pos == 0 {
                                first_buf
                            } else {
                                let mut b = [0u8; 8];
                                r.read_exact(&mut b)?;
                                b
                            };
                            slot_pos += 1;
                            bytes.extend_from_slice(&buf);
                        }
                        bytes.truncate(var.type_code as usize);
                        str_cols[vi].push(bytes);
                    }
                }
                case_idx += 1;
            }
        } else {
            let mut bc = BytecodeReader::new(reader, is_le, bias, sysmis_threshold);
            let mut case_idx = 0usize;
            'outer: loop {
                if expected_cases.is_some_and(|n| case_idx >= n) || vars.is_empty() {
                    break;
                }
                for (vi, var) in vars.iter().enumerate() {
                    if var.type_code == 0 {
                        match bc.read_numeric_slot()? {
                            Some(val) => num_cols[vi].push(val),
                            None => {
                                if vi == 0 {
                                    break 'outer;
                                }
                                return Err(sav_err("unexpected EOF mid-case in bytecode stream"));
                            }
                        }
                    } else {
                        let mut bytes = Vec::with_capacity(var.slot_count * 8);
                        for s in 0..var.slot_count {
                            match bc.read_string_slot()? {
                                Some(chunk) => bytes.extend_from_slice(&chunk),
                                None => {
                                    if vi == 0 && s == 0 {
                                        break 'outer;
                                    }
                                    return Err(sav_err(
                                        "unexpected EOF mid-string in bytecode stream",
                                    ));
                                }
                            }
                        }
                        bytes.truncate(var.type_code as usize);
                        str_cols[vi].push(bytes);
                    }
                }
                case_idx += 1;
            }
        }
        Ok(())
    };

    if is_zsav || compression == 2 {
        // Read ZHeader (24 bytes) -> ZTrailer -> decompress ZLIB blocks.
        let _zheader_ofs = dyn_read_i64(&mut r, is_le)?;
        let ztrailer_ofs = dyn_read_i64(&mut r, is_le)?;
        let _ztrailer_len = dyn_read_i64(&mut r, is_le)?;

        if ztrailer_ofs < 0 {
            return Err(sav_err("invalid negative ztrailer_ofs"));
        }
        r.seek(SeekFrom::Start(ztrailer_ofs as u64))?;
        let _zbias = dyn_read_i64(&mut r, is_le)?;
        let _zzero = dyn_read_i64(&mut r, is_le)?;
        let _block_size = dyn_read_i32(&mut r, is_le)?;
        let n_blocks = dyn_read_i32(&mut r, is_le)?;
        if n_blocks < 0 {
            return Err(sav_err("negative ztrailer block count"));
        }

        let mut blocks = Vec::with_capacity(n_blocks as usize);
        for _ in 0..n_blocks {
            let _uncomp_ofs = dyn_read_i64(&mut r, is_le)?;
            let comp_ofs = dyn_read_i64(&mut r, is_le)?;
            let uncomp_size = dyn_read_i32(&mut r, is_le)?;
            let comp_size = dyn_read_i32(&mut r, is_le)?;
            if comp_ofs < 0 || comp_size < 0 || uncomp_size < 0 {
                return Err(sav_err("invalid ztrailer block descriptor"));
            }
            blocks.push((comp_ofs as u64, comp_size as usize, uncomp_size as usize));
        }

        let mut decompressed = Vec::new();
        for (comp_ofs, comp_size, uncomp_size) in blocks {
            r.seek(SeekFrom::Start(comp_ofs))?;
            let mut comp_buf = vec![0u8; comp_size];
            r.read_exact(&mut comp_buf)?;
            let mut decoder = ZlibDecoder::new(&comp_buf[..]);
            let mut out = Vec::with_capacity(uncomp_size);
            decoder.read_to_end(&mut out)?;
            decompressed.extend_from_slice(&out);
        }
        decode_bytecode_stream(
            Box::new(Cursor::new(decompressed)),
            &mut num_cols,
            &mut str_cols,
        )?;
    } else {
        decode_bytecode_stream(Box::new(r), &mut num_cols, &mut str_cols)?;
    }

    // Build Polars Columns & VariableMetadata for each logical variable.
    let raw_names: Vec<String> = logical_vars
        .iter()
        .map(|lv| vars[lv.slot_indices[0]].long_name.clone())
        .collect();
    let sanitized = sanitize_column_names(&raw_names);

    let mut df_cols: Vec<Column> = Vec::with_capacity(logical_vars.len());
    let mut variables: IndexMap<String, VariableMetadata> =
        IndexMap::with_capacity(logical_vars.len());
    let mut old_to_new_name: HashMap<String, String> = HashMap::new();

    for (li, (lv, san)) in logical_vars.iter().zip(sanitized.iter()).enumerate() {
        let primary_idx = lv.slot_indices[0];
        let primary = &vars[primary_idx];
        old_to_new_name.insert(primary.long_name.clone(), san.name.clone());
        old_to_new_name.insert(primary.short_name.clone(), san.name.clone());

        let (type_code, fmt_width, decimals) = unpack_format(primary.print_format);
        let var_type = if let Some(total_len) = lv.total_string_len {
            VariableType::String {
                max_bytes: total_len.clamp(1, MAX_STRING_BYTES),
            }
        } else if primary.type_code > 0 {
            VariableType::String {
                max_bytes: (primary.type_code as usize).clamp(1, MAX_STRING_BYTES),
            }
        } else {
            format_code_to_var_type(type_code, fmt_width as usize)
        };

        // Construct Polars Column.
        let n_rows = if primary.type_code == 0 {
            num_cols[primary_idx].len()
        } else {
            str_cols[primary_idx].len()
        };

        let col = if var_type.is_string() {
            let mut strings = Vec::with_capacity(n_rows);
            for row_i in 0..n_rows {
                let mut combined = Vec::new();
                if let Some(total_len) = lv.total_string_len {
                    for (seg_i, &slot_vi) in lv.slot_indices.iter().enumerate() {
                        let raw_seg = &str_cols[slot_vi][row_i];
                        if seg_i + 1 < lv.slot_indices.len() {
                            let take = raw_seg.len().min(252);
                            combined.extend_from_slice(&raw_seg[..take]);
                        } else {
                            let rem = total_len.saturating_sub(combined.len());
                            let take = raw_seg.len().min(rem);
                            combined.extend_from_slice(&raw_seg[..take]);
                        }
                    }
                } else {
                    combined.extend_from_slice(&str_cols[primary_idx][row_i]);
                }
                let s = decode_bytes(&combined, encoding)
                    .trim_end_matches([' ', '\0'])
                    .to_string();
                strings.push(s);
            }
            Column::from(Series::new(PlSmallStr::from(san.name.as_str()), strings))
        } else if matches!(var_type, VariableType::Date { .. }) {
            let spss_vals = &num_cols[primary_idx];
            match var_type {
                VariableType::Date {
                    format: DateFormat::TimeHhMmSs,
                } => {
                    // Store Time as f64 seconds (compatible with StatNova's column_to_f64).
                    Column::from(Series::new(
                        PlSmallStr::from(san.name.as_str()),
                        spss_vals.as_slice(),
                    ))
                }
                VariableType::Date {
                    format: DateFormat::DateTimeDdMmmYyyyHhMmSs | DateFormat::IsoDateTime,
                } => {
                    let ms: Vec<Option<i64>> = spss_vals
                        .iter()
                        .map(|opt| {
                            opt.map(|secs| {
                                ((secs - SPSS_EPOCH_OFFSET_SECS) * 1000.0).round() as i64
                            })
                        })
                        .collect();
                    let s = Series::new(PlSmallStr::from(san.name.as_str()), ms)
                        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))?;
                    Column::from(s)
                }
                _ => {
                    let days: Vec<Option<i32>> = spss_vals
                        .iter()
                        .map(|opt| {
                            opt.map(|secs| {
                                ((secs - SPSS_EPOCH_OFFSET_SECS) / 86_400.0).round() as i32
                            })
                        })
                        .collect();
                    let s = Series::new(PlSmallStr::from(san.name.as_str()), days)
                        .cast(&DataType::Date)?;
                    Column::from(s)
                }
            }
        } else {
            Column::from(Series::new(
                PlSmallStr::from(san.name.as_str()),
                num_cols[primary_idx].as_slice(),
            ))
        };

        df_cols.push(col);

        // Construct VariableMetadata.
        let mut meta = match &var_type {
            VariableType::String { max_bytes } => {
                VariableMetadata::new_string(&san.name, *max_bytes)?
            }
            VariableType::Date { format } => VariableMetadata::new_date(&san.name, *format)?,
            _ => {
                let mut m = VariableMetadata::new_numeric(&san.name)?;
                m.var_type = var_type.clone();
                m.width = fmt_width.clamp(1, 40);
                m.decimals = decimals.min(16);
                if u32::from(m.decimals) >= m.width
                    && !matches!(m.var_type, VariableType::Scientific)
                {
                    m.width = (u32::from(m.decimals) + 1).min(40);
                }
                m
            }
        };

        meta.label = primary.label.clone().or_else(|| san.original_label.clone());
        meta.columns = primary.display_columns.max(1);
        meta.align = primary.align;
        if primary.measure != MeasureLevel::Unknown {
            meta.measure = primary.measure;
        }

        // Value labels (merge Type 3/4 and Subtype 21).
        for (k, lbl) in &primary.value_labels {
            meta.value_labels.insert(k.clone(), lbl.clone());
        }
        if let Some(entries) = long_str_val_labels
            .get(&primary.long_name)
            .or_else(|| long_str_val_labels.get(&primary.short_name))
        {
            for (k, lbl) in entries {
                meta.value_labels.insert(k.clone(), lbl.clone());
            }
        }

        // Missing values (Type 2 and Subtype 22).
        if var_type.is_string() {
            let mut str_missing: Vec<String> = Vec::new();
            if primary.n_missing > 0 {
                for raw in &primary.missing_raw {
                    let s = decode_bytes(raw, encoding)
                        .trim_end_matches(' ')
                        .to_string();
                    if !s.is_empty() && s.len() <= 8 {
                        str_missing.push(s);
                    }
                }
            }
            if let Some(extra) = long_str_missing
                .get(&primary.long_name)
                .or_else(|| long_str_missing.get(&primary.short_name))
            {
                for s in extra {
                    if !s.is_empty() && s.len() <= 8 && !str_missing.contains(s) {
                        str_missing.push(s.clone());
                    }
                }
            }
            str_missing.truncate(3);
            if !str_missing.is_empty() {
                meta.missing_values = MissingValues::DiscreteString(str_missing);
            }
        } else {
            let decode_miss_f64 = |b: &[u8; 8]| dyn_f64_from_bytes(b, is_le);
            let mv = match primary.n_missing {
                1..=3 => {
                    let vals: Vec<OrderedFloat<f64>> = primary
                        .missing_raw
                        .iter()
                        .map(|b| OrderedFloat(decode_miss_f64(b)))
                        .filter(|v| v.0.is_finite())
                        .collect();
                    if vals.is_empty() {
                        MissingValues::None
                    } else {
                        MissingValues::DiscreteNumeric(vals)
                    }
                }
                -2 if primary.missing_raw.len() >= 2 => {
                    let lo = decode_miss_f64(&primary.missing_raw[0]);
                    let hi = decode_miss_f64(&primary.missing_raw[1]);
                    MissingValues::RangeNumeric {
                        low: if lo <= lowest_threshold || lo <= -1e307 {
                            None
                        } else {
                            Some(OrderedFloat(lo))
                        },
                        high: if hi >= highest_threshold || hi >= 1e307 {
                            None
                        } else {
                            Some(OrderedFloat(hi))
                        },
                        discrete: None,
                    }
                }
                -3 if primary.missing_raw.len() >= 3 => {
                    let lo = decode_miss_f64(&primary.missing_raw[0]);
                    let hi = decode_miss_f64(&primary.missing_raw[1]);
                    let d = decode_miss_f64(&primary.missing_raw[2]);
                    MissingValues::RangeNumeric {
                        low: if lo <= lowest_threshold || lo <= -1e307 {
                            None
                        } else {
                            Some(OrderedFloat(lo))
                        },
                        high: if hi >= highest_threshold || hi >= 1e307 {
                            None
                        } else {
                            Some(OrderedFloat(hi))
                        },
                        discrete: if d.is_finite() {
                            Some(OrderedFloat(d))
                        } else {
                            None
                        },
                    }
                }
                _ => MissingValues::None,
            };
            if mv.validate(&meta.var_type).is_ok() {
                meta.missing_values = mv;
            }
        }

        meta.custom_attributes = primary.custom_attributes.clone();
        let _ = li;
        variables.insert(san.name.clone(), meta);
    }

    let row_len = df_cols.first().map_or(0, Column::len);
    let df = if df_cols.is_empty() {
        DataFrame::empty()
    } else {
        DataFrame::new(row_len, df_cols)?
    };

    // Weight variable (1-based slot index).
    let weight_variable = if weight_index > 0 {
        slot_to_var_idx
            .get((weight_index - 1) as usize)
            .and_then(|opt| *opt)
            .and_then(|vi| old_to_new_name.get(&vars[vi].long_name))
            .cloned()
    } else {
        None
    };

    // Subtype 7 (Multiple Response Sets), remapping variable names if sanitized.
    let mut multiple_response_sets = IndexMap::new();
    for p in &sub7_payloads {
        for (set_name, mut set) in parse_subtype_7(p, encoding, &short_to_long) {
            set.variables = set
                .variables
                .into_iter()
                .map(|v| old_to_new_name.get(&v).cloned().unwrap_or(v))
                .collect();
            if set.variables.iter().all(|v| variables.contains_key(v)) && set.validate().is_ok() {
                multiple_response_sets.insert(set_name, set);
            }
        }
    }

    let ds_name = dataset_name
        .map(str::to_string)
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "DataSet1".into());

    Dataset::from_parts(DatasetParts {
        name: ds_name,
        file_path: Some(path.to_path_buf()),
        df,
        variables,
        multiple_response_sets,
        weight_variable,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes,
    })
    .map_err(IoError::from)
}

// ---------------------------------------------------------------------------
// SPSS .sav / .zsav Writer
// ---------------------------------------------------------------------------

/// Generates unique 8-byte uppercase ASCII short names for every variable.
fn assign_short_names(names: &[&str]) -> Vec<String> {
    let mut used: HashSet<String> = HashSet::with_capacity(names.len());
    let mut out = Vec::with_capacity(names.len());

    for (idx, &long) in names.iter().enumerate() {
        let mut base = String::with_capacity(8);
        for c in long.chars() {
            if c.is_ascii_alphanumeric() || c == '_' || c == '@' || c == '$' || c == '#' {
                base.push(c.to_ascii_uppercase());
            } else {
                base.push('_');
            }
            if base.len() >= 8 {
                break;
            }
        }
        if base.is_empty()
            || !base
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '@')
        {
            base = format!("V{idx}");
        }
        base.truncate(8);

        let mut cand = base.clone();
        let mut seq = 1usize;
        while used.contains(&cand) {
            let suffix = format!("_{seq}");
            let keep = 8usize.saturating_sub(suffix.len());
            cand = format!("{}{}", &base[..base.len().min(keep)], suffix);
            seq += 1;
        }
        used.insert(cand.clone());
        out.push(cand);
    }
    out
}

fn write_short_name_8<W: Write>(w: &mut W, name: &str) -> IoResult<()> {
    let mut buf = [b' '; 8];
    let bytes = name.as_bytes();
    let n = bytes.len().min(8);
    buf[..n].copy_from_slice(&bytes[..n]);
    w.write_all(&buf)?;
    Ok(())
}

fn write_record_7<W: Write>(
    w: &mut W,
    subtype: i32,
    size: i32,
    count: i32,
    payload: &[u8],
) -> IoResult<()> {
    w.write_i32::<LittleEndian>(7)?;
    w.write_i32::<LittleEndian>(subtype)?;
    w.write_i32::<LittleEndian>(size)?;
    w.write_i32::<LittleEndian>(count)?;
    w.write_all(payload)?;
    Ok(())
}

/// Writes a [`Dataset`] to an SPSS `.sav` (`$FL2`) or `.zsav` (`$FL3`) file.
pub fn write_sav(
    dataset: &Dataset,
    path: impl AsRef<Path>,
    options: &SavWriteOptions,
) -> IoResult<()> {
    let encoding = encoding_rs::UTF_8;
    let is_zsav = options.compression == SavCompression::Zlib;
    let compression_code: i32 = match options.compression {
        SavCompression::None => 0,
        SavCompression::Bytecode => 1,
        SavCompression::Zlib => 2,
    };

    let active_indices: Vec<usize> = if options.apply_filter && dataset.filter_variable().is_some()
    {
        dataset
            .active_row_mask()?
            .into_iter()
            .enumerate()
            .filter_map(|(i, keep)| if keep { Some(i) } else { None })
            .collect()
    } else {
        (0..dataset.row_count()).collect()
    };
    let ncases = i32::try_from(active_indices.len()).unwrap_or(-1);

    // Pre-extract columns.
    enum ColData {
        Numeric(Vec<Option<f64>>),
        String(Vec<Vec<u8>>),
    }

    let var_names = dataset.variable_names();
    let short_names = assign_short_names(&var_names);
    let mut long_to_short: HashMap<&str, String> = HashMap::new();
    for (&long, short) in var_names.iter().zip(short_names.iter()) {
        long_to_short.insert(long, short.clone());
    }

    let mut col_data = Vec::with_capacity(dataset.var_count());
    for &name in &var_names {
        let meta = dataset
            .get_variable(name)
            .ok_or_else(|| sav_err(format!("missing metadata for '{name}'")))?;
        if meta.var_type.is_string() {
            let vals = dataset.extract_valid_str(name, true, false)?;
            let mut bytes_vec = Vec::with_capacity(active_indices.len());
            for &r in &active_indices {
                let s = vals[r].as_deref().unwrap_or("");
                bytes_vec.push(encode_string(s, encoding));
            }
            col_data.push(ColData::String(bytes_vec));
        } else {
            let vals = dataset.extract_valid_f64(name, true, false)?;
            let mut filtered = Vec::with_capacity(active_indices.len());
            for &r in &active_indices {
                filtered.push(vals[r]);
            }
            col_data.push(ColData::Numeric(filtered));
        }
    }

    // Build physical Record Type 2 segments (splitting >255 byte strings for Subtype 14).
    struct PhysicalSegment<'a> {
        short_name: String,
        type_code: i32,
        slot_count: usize,
        meta: Option<&'a VariableMetadata>,
        var_idx: usize,
        seg_offset: usize,
        seg_payload_len: usize,
    }

    let mut segments: Vec<PhysicalSegment<'_>> = Vec::new();
    let mut vls_records: Vec<(String, usize)> = Vec::new();
    let mut short_to_long_pairs: Vec<(String, String)> = Vec::new();
    let mut used_seg_names: HashSet<String> = short_names.iter().cloned().collect();
    let mut weight_slot_index: i32 = 0;
    let mut current_slot_1based: i32 = 1;
    let mut var_idx_to_first_slot: Vec<i32> = vec![0; var_names.len()];

    for (vi, (&long_name, short_name)) in var_names.iter().zip(short_names.iter()).enumerate() {
        let meta = dataset
            .get_variable(long_name)
            .ok_or_else(|| sav_err("missing metadata"))?;
        var_idx_to_first_slot[vi] = current_slot_1based;
        if dataset.weight_variable() == Some(long_name) {
            weight_slot_index = current_slot_1based;
        }
        if long_name != short_name {
            short_to_long_pairs.push((short_name.clone(), long_name.to_string()));
        }

        match &meta.var_type {
            VariableType::String { max_bytes } if *max_bytes > 255 => {
                vls_records.push((short_name.clone(), *max_bytes));
                let n_segs = (*max_bytes).div_ceil(252);
                let mut offset = 0usize;
                for seg_i in 0..n_segs {
                    let is_last = seg_i + 1 == n_segs;
                    let payload_len = if is_last { max_bytes - offset } else { 252 };
                    let seg_type_code = if is_last {
                        payload_len.max(1) as i32
                    } else {
                        255
                    };
                    let seg_slots = (seg_type_code as usize).div_ceil(8);
                    let seg_short = if seg_i == 0 {
                        short_name.clone()
                    } else {
                        let mut k = seg_i;
                        loop {
                            let cand = format!("{}{k}", &short_name[..short_name.len().min(5)]);
                            if used_seg_names.insert(cand.clone()) {
                                break cand;
                            }
                            k += 1;
                        }
                    };
                    segments.push(PhysicalSegment {
                        short_name: seg_short,
                        type_code: seg_type_code,
                        slot_count: seg_slots,
                        meta: if seg_i == 0 { Some(meta) } else { None },
                        var_idx: vi,
                        seg_offset: offset,
                        seg_payload_len: payload_len,
                    });
                    current_slot_1based += seg_slots as i32;
                    offset += payload_len;
                }
            }
            VariableType::String { max_bytes } => {
                let tc = (*max_bytes).max(1) as i32;
                let slots = (tc as usize).div_ceil(8);
                segments.push(PhysicalSegment {
                    short_name: short_name.clone(),
                    type_code: tc,
                    slot_count: slots,
                    meta: Some(meta),
                    var_idx: vi,
                    seg_offset: 0,
                    seg_payload_len: tc as usize,
                });
                current_slot_1based += slots as i32;
            }
            _ => {
                segments.push(PhysicalSegment {
                    short_name: short_name.clone(),
                    type_code: 0,
                    slot_count: 1,
                    meta: Some(meta),
                    var_idx: vi,
                    seg_offset: 0,
                    seg_payload_len: 8,
                });
                current_slot_1based += 1;
            }
        }
    }

    let nominal_case_size = current_slot_1based - 1;
    let file = File::create(path.as_ref())?;
    let mut w = BufWriter::new(file);

    // 1. Header Record (176 bytes).
    w.write_all(if is_zsav { MAGIC_ZSAV } else { MAGIC_SAV })?;
    let mut prod = [b' '; 60];
    let prod_txt = b"@(#) StatNova SPSS System File";
    prod[..prod_txt.len()].copy_from_slice(prod_txt);
    w.write_all(&prod)?;
    w.write_i32::<LittleEndian>(2)?; // layout_code = 2 (LE)
    w.write_i32::<LittleEndian>(nominal_case_size)?;
    w.write_i32::<LittleEndian>(compression_code)?;
    w.write_i32::<LittleEndian>(weight_slot_index)?;
    w.write_i32::<LittleEndian>(ncases)?;
    w.write_f64::<LittleEndian>(DEFAULT_BIAS)?;

    let now = Utc::now();
    let date_s = now.format("%d %b %y").to_string();
    let time_s = now.format("%H:%M:%S").to_string();
    let mut date_buf = [b' '; 9];
    date_buf[..date_s.len().min(9)].copy_from_slice(&date_s.as_bytes()[..date_s.len().min(9)]);
    w.write_all(&date_buf)?;
    let mut time_buf = [b' '; 8];
    time_buf[..time_s.len().min(8)].copy_from_slice(&time_s.as_bytes()[..time_s.len().min(8)]);
    w.write_all(&time_buf)?;

    let mut lbl_buf = [b' '; 64];
    if let Some(fl) = dataset.custom_attributes.get("file_label") {
        let fb = encode_string(fl, encoding);
        let n = fb.len().min(64);
        lbl_buf[..n].copy_from_slice(&fb[..n]);
    }
    w.write_all(&lbl_buf)?;
    w.write_all(&[0u8; 3])?;

    // 2. Variable Records (Type 2).
    for seg in &segments {
        w.write_i32::<LittleEndian>(2)?;
        w.write_i32::<LittleEndian>(seg.type_code)?;

        let label_bytes = seg
            .meta
            .and_then(|m| m.label.as_deref())
            .map(|l| encode_string(l, encoding));
        w.write_i32::<LittleEndian>(if label_bytes.is_some() { 1 } else { 0 })?;

        let (n_missing, missing_bytes): (i32, Vec<[u8; 8]>) = match seg.meta {
            Some(m) if seg.type_code == 0 => match &m.missing_values {
                MissingValues::DiscreteNumeric(vals) => {
                    let b: Vec<[u8; 8]> = vals
                        .iter()
                        .take(3)
                        .map(|v| {
                            let mut buf = [0u8; 8];
                            LittleEndian::write_f64(&mut buf, v.0);
                            buf
                        })
                        .collect();
                    (b.len() as i32, b)
                }
                MissingValues::RangeNumeric {
                    low,
                    high,
                    discrete,
                } => {
                    let mut b = Vec::with_capacity(3);
                    let mut lo_buf = [0u8; 8];
                    LittleEndian::write_f64(&mut lo_buf, low.map_or(SYSMIS_F64, |v| v.0));
                    b.push(lo_buf);
                    let mut hi_buf = [0u8; 8];
                    LittleEndian::write_f64(&mut hi_buf, high.map_or(HIGHEST_F64, |v| v.0));
                    b.push(hi_buf);
                    if let Some(d) = discrete {
                        let mut d_buf = [0u8; 8];
                        LittleEndian::write_f64(&mut d_buf, d.0);
                        b.push(d_buf);
                        (-3, b)
                    } else {
                        (-2, b)
                    }
                }
                _ => (0, Vec::new()),
            },
            Some(m) if seg.type_code <= 8 => match &m.missing_values {
                MissingValues::DiscreteString(vals) => {
                    let b: Vec<[u8; 8]> = vals
                        .iter()
                        .take(3)
                        .map(|s| {
                            let mut buf = [b' '; 8];
                            let sb = encode_string(s, encoding);
                            let n = sb.len().min(8);
                            buf[..n].copy_from_slice(&sb[..n]);
                            buf
                        })
                        .collect();
                    (b.len() as i32, b)
                }
                _ => (0, Vec::new()),
            },
            _ => (0, Vec::new()),
        };
        w.write_i32::<LittleEndian>(n_missing)?;

        let fmt_packed = match seg.meta {
            Some(m) => {
                let code = var_type_to_format_code(&m.var_type);
                let width = if seg.type_code > 0 {
                    seg.type_code as u32
                } else {
                    m.width
                };
                pack_format(code, width, m.decimals)
            }
            None => pack_format(1, seg.type_code as u32, 0),
        };
        w.write_i32::<LittleEndian>(fmt_packed)?;
        w.write_i32::<LittleEndian>(fmt_packed)?;
        write_short_name_8(&mut w, &seg.short_name)?;

        if let Some(lb) = label_bytes {
            w.write_i32::<LittleEndian>(lb.len() as i32)?;
            write_padded_string(&mut w, &lb)?;
        }
        for mb in &missing_bytes {
            w.write_all(mb)?;
        }

        // Continuation slots for strings > 8 bytes.
        for _ in 1..seg.slot_count {
            w.write_i32::<LittleEndian>(2)?;
            w.write_i32::<LittleEndian>(-1)?;
            w.write_i32::<LittleEndian>(0)?;
            w.write_i32::<LittleEndian>(0)?;
            w.write_i32::<LittleEndian>(0)?;
            w.write_i32::<LittleEndian>(0)?;
            w.write_all(b"        ")?;
        }
    }

    // 3. Value Labels (Type 3 + 4) for numeric and short strings (<= 8 bytes),
    //    and Subtype 21 for long strings (> 8 bytes).
    let mut sub21_buf = Vec::new();
    let mut sub22_buf = Vec::new();

    for (vi, &long_name) in var_names.iter().enumerate() {
        let meta = dataset
            .get_variable(long_name)
            .ok_or_else(|| sav_err("missing metadata"))?;
        let is_long_str =
            matches!(meta.var_type, VariableType::String { max_bytes } if max_bytes > 8);

        if !meta.value_labels.is_empty() {
            if is_long_str {
                let name_b = encode_string(long_name, encoding);
                let width = match meta.var_type {
                    VariableType::String { max_bytes } => max_bytes as i32,
                    _ => 8,
                };
                sub21_buf.write_i32::<LittleEndian>(name_b.len() as i32)?;
                sub21_buf.write_all(&name_b)?;
                sub21_buf.write_i32::<LittleEndian>(width)?;
                sub21_buf.write_i32::<LittleEndian>(meta.value_labels.len() as i32)?;
                for (k, lbl) in meta.value_labels.iter() {
                    if let ValueKey::String(s) = k {
                        let vb = encode_string(s, encoding);
                        let lb = encode_string(lbl, encoding);
                        sub21_buf.write_i32::<LittleEndian>(vb.len() as i32)?;
                        sub21_buf.write_all(&vb)?;
                        sub21_buf.write_i32::<LittleEndian>(lb.len() as i32)?;
                        sub21_buf.write_all(&lb)?;
                    }
                }
            } else {
                let mut entries: Vec<([u8; 8], Vec<u8>)> = Vec::new();
                for (k, lbl) in meta.value_labels.iter() {
                    let mut vbuf = [b' '; 8];
                    match k {
                        ValueKey::Numeric(v) => LittleEndian::write_f64(&mut vbuf, v.0),
                        ValueKey::String(s) => {
                            let sb = encode_string(s, encoding);
                            let n = sb.len().min(8);
                            vbuf[..n].copy_from_slice(&sb[..n]);
                        }
                    }
                    let mut lb = encode_string(lbl, encoding);
                    lb.truncate(255);
                    entries.push((vbuf, lb));
                }
                w.write_i32::<LittleEndian>(3)?;
                w.write_i32::<LittleEndian>(entries.len() as i32)?;
                for (vbuf, lb) in &entries {
                    w.write_all(vbuf)?;
                    w.write_u8(lb.len() as u8)?;
                    w.write_all(lb)?;
                    let total = 1 + lb.len();
                    let pad = (8 - (total % 8)) % 8;
                    if pad > 0 {
                        w.write_all(&[0u8; 8][..pad])?;
                    }
                }
                w.write_i32::<LittleEndian>(4)?;
                w.write_i32::<LittleEndian>(1)?;
                w.write_i32::<LittleEndian>(var_idx_to_first_slot[vi])?;
            }
        }

        if is_long_str {
            if let MissingValues::DiscreteString(vals) = &meta.missing_values {
                let name_b = encode_string(long_name, encoding);
                sub22_buf.write_i32::<LittleEndian>(name_b.len() as i32)?;
                sub22_buf.write_all(&name_b)?;
                sub22_buf.write_u8(vals.len().min(3) as u8)?;
                for s in vals.iter().take(3) {
                    let sb = encode_string(s, encoding);
                    sub22_buf.write_i32::<LittleEndian>(sb.len() as i32)?;
                    sub22_buf.write_all(&sb)?;
                }
            }
        }
    }

    // 4. Document Record (Type 6).
    if let Some(docs) = dataset.custom_attributes.get("documents") {
        let lines: Vec<&str> = docs.lines().collect();
        if !lines.is_empty() {
            w.write_i32::<LittleEndian>(6)?;
            w.write_i32::<LittleEndian>(lines.len() as i32)?;
            for line in lines {
                let mut buf = [b' '; 80];
                let b = encode_string(line, encoding);
                let n = b.len().min(80);
                buf[..n].copy_from_slice(&b[..n]);
                w.write_all(&buf)?;
            }
        }
    }

    // 5. Machine & Extension Records (Type 7).
    // Subtype 3: Machine Integer Info.
    let mut sub3 = Vec::with_capacity(32);
    for v in [1i32, 0, 0, -1, 1, 1, 2, 65001] {
        sub3.write_i32::<LittleEndian>(v)?;
    }
    write_record_7(&mut w, 3, 4, 8, &sub3)?;

    // Subtype 4: Machine Floating-Point Info.
    let mut sub4 = Vec::with_capacity(24);
    sub4.write_f64::<LittleEndian>(SYSMIS_F64)?;
    sub4.write_f64::<LittleEndian>(HIGHEST_F64)?;
    sub4.write_f64::<LittleEndian>(f64::from_bits(SYSMIS_F64.to_bits() - 1))?;
    write_record_7(&mut w, 4, 8, 3, &sub4)?;

    // Subtype 7: Multiple Response Sets.
    if !dataset.multiple_response_sets().is_empty() {
        let mut lines = Vec::new();
        for set in dataset.multiple_response_sets().values() {
            let lbl = set.label.as_deref().unwrap_or("");
            let vars_joined = set
                .variables
                .iter()
                .map(|v| {
                    long_to_short
                        .get(v.as_str())
                        .cloned()
                        .unwrap_or_else(|| v.clone())
                })
                .collect::<Vec<_>>()
                .join(" ");
            let line = match &set.set_type {
                MultipleResponseType::Dichotomy { counted_value } => {
                    let cv = counted_value.to_string();
                    format!(
                        "{}=D {} {} {} {} {}",
                        set.name,
                        cv.len(),
                        cv,
                        lbl.len(),
                        lbl,
                        vars_joined
                    )
                }
                MultipleResponseType::Category { .. } => {
                    format!("{}=C {} {} {}", set.name, lbl.len(), lbl, vars_joined)
                }
            };
            lines.push(line);
        }
        let payload = encode_string(&lines.join("\n"), encoding);
        write_record_7(&mut w, 7, 1, payload.len() as i32, &payload)?;
    }

    // Subtype 11: Variable Display Parameters (3 i32 per physical segment).
    let mut sub11 = Vec::with_capacity(segments.len() * 12);
    for seg in &segments {
        let (measure_code, cols, align_code) = match seg.meta {
            Some(m) => {
                let mc = match m.measure {
                    MeasureLevel::Nominal => 1,
                    MeasureLevel::Ordinal => 2,
                    MeasureLevel::Scale => 3,
                    MeasureLevel::Unknown => 0,
                };
                let ac = match m.align {
                    Alignment::Left => 0,
                    Alignment::Right => 1,
                    Alignment::Center => 2,
                };
                (mc, m.columns as i32, ac)
            }
            None => (1, 8, 0),
        };
        sub11.write_i32::<LittleEndian>(measure_code)?;
        sub11.write_i32::<LittleEndian>(cols)?;
        sub11.write_i32::<LittleEndian>(align_code)?;
    }
    write_record_7(&mut w, 11, 4, (segments.len() * 3) as i32, &sub11)?;

    // Subtype 13: Long Variable Names.
    if !short_to_long_pairs.is_empty() {
        let joined = short_to_long_pairs
            .iter()
            .map(|(s, l)| format!("{s}={l}"))
            .collect::<Vec<_>>()
            .join("\t");
        let payload = encode_string(&joined, encoding);
        write_record_7(&mut w, 13, 1, payload.len() as i32, &payload)?;
    }

    // Subtype 14: Very Long String Variables.
    if !vls_records.is_empty() {
        let mut payload = Vec::new();
        for (short, len) in &vls_records {
            payload.extend_from_slice(format!("{short}={len:05}\0\t").as_bytes());
        }
        write_record_7(&mut w, 14, 1, payload.len() as i32, &payload)?;
    }

    // Subtype 18: Variable Custom Attributes.
    let mut attr_entries = Vec::new();
    for &name in &var_names {
        if let Some(m) = dataset.get_variable(name) {
            if !m.custom_attributes.is_empty() {
                let pairs = m
                    .custom_attributes
                    .iter()
                    .map(|(k, v)| format!("{k}='{}'", v.replace('\'', "''")))
                    .collect::<Vec<_>>()
                    .join("\n");
                attr_entries.push(format!("{name}({pairs})"));
            }
        }
    }
    if !attr_entries.is_empty() {
        let payload = encode_string(&attr_entries.join("/"), encoding);
        write_record_7(&mut w, 18, 1, payload.len() as i32, &payload)?;
    }

    // Subtype 20: Character Encoding.
    let enc_bytes = b"UTF-8";
    write_record_7(&mut w, 20, 1, enc_bytes.len() as i32, enc_bytes)?;

    // Subtype 21 & 22: Long string value labels & missing values.
    if !sub21_buf.is_empty() {
        write_record_7(&mut w, 21, 1, sub21_buf.len() as i32, &sub21_buf)?;
    }
    if !sub22_buf.is_empty() {
        write_record_7(&mut w, 22, 1, sub22_buf.len() as i32, &sub22_buf)?;
    }

    // 6. Dictionary Termination (Type 999).
    w.write_i32::<LittleEndian>(999)?;
    w.write_i32::<LittleEndian>(0)?;

    // 7. Data Section.
    let write_uncompressed = |out: &mut dyn Write| -> IoResult<()> {
        for r in 0..active_indices.len() {
            for seg in &segments {
                match &col_data[seg.var_idx] {
                    ColData::Numeric(vals) => {
                        let v = vals[r].filter(|x| x.is_finite()).unwrap_or(SYSMIS_F64);
                        out.write_f64::<LittleEndian>(v)?;
                    }
                    ColData::String(rows) => {
                        let total_bytes = seg.slot_count * 8;
                        let mut buf = vec![b' '; total_bytes];
                        let src = &rows[r];
                        if seg.seg_offset < src.len() {
                            let avail = (src.len() - seg.seg_offset).min(seg.seg_payload_len);
                            buf[..avail]
                                .copy_from_slice(&src[seg.seg_offset..seg.seg_offset + avail]);
                        }
                        out.write_all(&buf)?;
                    }
                }
            }
        }
        Ok(())
    };

    let write_bytecode = |out: &mut dyn Write| -> IoResult<()> {
        let mut bc = BytecodeWriter::new(out, DEFAULT_BIAS);
        for r in 0..active_indices.len() {
            for seg in &segments {
                match &col_data[seg.var_idx] {
                    ColData::Numeric(vals) => bc.write_numeric(vals[r])?,
                    ColData::String(rows) => {
                        let total_bytes = seg.slot_count * 8;
                        let mut buf = vec![b' '; total_bytes];
                        let src = &rows[r];
                        if seg.seg_offset < src.len() {
                            let avail = (src.len() - seg.seg_offset).min(seg.seg_payload_len);
                            buf[..avail]
                                .copy_from_slice(&src[seg.seg_offset..seg.seg_offset + avail]);
                        }
                        for &arr in buf.as_chunks::<8>().0 {
                            bc.write_string_slot(arr)?;
                        }
                    }
                }
            }
        }
        let _ = bc.finish()?;
        Ok(())
    };

    match options.compression {
        SavCompression::None => write_uncompressed(&mut w)?,
        SavCompression::Bytecode => write_bytecode(&mut w)?,
        SavCompression::Zlib => {
            let mut bytecode_buf = Vec::new();
            write_bytecode(&mut bytecode_buf)?;

            w.flush()?;
            let zheader_ofs = w.stream_position()?;
            // Placeholder 24-byte ZHeader.
            w.write_all(&[0u8; 24])?;

            let mut block_meta: Vec<(i64, i64, i32, i32)> = Vec::new();
            let mut uncomp_ofs = zheader_ofs as i64;
            let chunks: Vec<&[u8]> = if bytecode_buf.is_empty() {
                vec![&[]]
            } else {
                bytecode_buf.chunks(ZSAV_BLOCK_SIZE).collect()
            };

            for chunk in chunks {
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(chunk)?;
                let comp = encoder.finish()?;
                let comp_ofs = w.stream_position()? as i64;
                w.write_all(&comp)?;
                block_meta.push((uncomp_ofs, comp_ofs, chunk.len() as i32, comp.len() as i32));
                uncomp_ofs += chunk.len() as i64;
            }

            let ztrailer_ofs = w.stream_position()?;
            w.write_i64::<LittleEndian>(-100)?;
            w.write_i64::<LittleEndian>(0)?;
            w.write_i32::<LittleEndian>(ZSAV_BLOCK_SIZE as i32)?;
            w.write_i32::<LittleEndian>(block_meta.len() as i32)?;
            for (uo, co, us, cs) in block_meta {
                w.write_i64::<LittleEndian>(uo)?;
                w.write_i64::<LittleEndian>(co)?;
                w.write_i32::<LittleEndian>(us)?;
                w.write_i32::<LittleEndian>(cs)?;
            }
            let ztrailer_end = w.stream_position()?;
            let ztrailer_len = ztrailer_end - ztrailer_ofs;

            w.seek(SeekFrom::Start(zheader_ofs))?;
            w.write_i64::<LittleEndian>(zheader_ofs as i64)?;
            w.write_i64::<LittleEndian>(ztrailer_ofs as i64)?;
            w.write_i64::<LittleEndian>(ztrailer_len as i64)?;
        }
    }

    w.flush()?;
    Ok(())
}

/// Converts a Chrono `NaiveDateTime` to SPSS seconds since 1582-10-14 00:00:00.
pub fn datetime_to_spss_seconds(dt: NaiveDateTime) -> Option<f64> {
    let epoch = NaiveDate::from_ymd_opt(1582, 10, 14)?.and_hms_opt(0, 0, 0)?;
    let delta: TimeDelta = dt.signed_duration_since(epoch);
    Some(delta.num_milliseconds() as f64 / 1000.0)
}
