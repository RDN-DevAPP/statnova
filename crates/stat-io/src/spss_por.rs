//! Pure-Rust IBM SPSS Portable (`.por`) reader and writer.
//!
//! Implements the 80-column ASCII/base-30 SPSS Portable format (`SPSSPORT`),
//! preserving variable types, formats, labels, value labels, missing values,
//! and document records.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use chrono::Utc;
use indexmap::IndexMap;
use ordered_float::OrderedFloat;
use polars::prelude::{Column, DataFrame, DataType, NamedFrom, PlSmallStr, Series, TimeUnit};
use stat_core::dataset::{Dataset, DatasetParts, SPSS_EPOCH_OFFSET_SECS};
use stat_core::metadata::{
    DateFormat, MissingValues, SplitFileConfig, ValueKey, VariableMetadata, VariableType,
    MAX_STRING_BYTES,
};

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

fn por_err(detail: impl Into<String>) -> IoError {
    IoError::CorruptedFile {
        format: "POR".into(),
        detail: detail.into(),
    }
}

// ---------------------------------------------------------------------------
// Base-30 numeric codec
// ---------------------------------------------------------------------------

fn digit_to_val(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b - b'0')),
        b'A'..=b'T' => Some(u32::from(b - b'A') + 10),
        _ => None,
    }
}

fn val_to_digit(v: u32) -> char {
    match v {
        0..=9 => (b'0' + v as u8) as char,
        10..=29 => (b'A' + (v - 10) as u8) as char,
        _ => '0',
    }
}

/// Decodes an SPSS Portable base-30 floating-point token (without trailing `/`).
pub fn decode_base30_float(token: &str) -> IoResult<f64> {
    let s = token.trim();
    if s.is_empty() {
        return Err(por_err("empty base-30 numeric token"));
    }
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let neg = if bytes[pos] == b'-' {
        pos += 1;
        true
    } else if bytes[pos] == b'+' {
        pos += 1;
        false
    } else {
        false
    };

    let mut mantissa = 0.0f64;
    let mut saw_digit = false;
    while pos < bytes.len() {
        if let Some(d) = digit_to_val(bytes[pos]) {
            mantissa = mantissa * 30.0 + f64::from(d);
            saw_digit = true;
            pos += 1;
        } else {
            break;
        }
    }

    let mut frac_digits = 0i32;
    if pos < bytes.len() && bytes[pos] == b'.' {
        pos += 1;
        while pos < bytes.len() {
            if let Some(d) = digit_to_val(bytes[pos]) {
                mantissa = mantissa * 30.0 + f64::from(d);
                frac_digits += 1;
                saw_digit = true;
                pos += 1;
            } else {
                break;
            }
        }
    }

    if !saw_digit {
        return Err(por_err(format!("invalid base-30 number '{token}'")));
    }

    let mut exp = 0i32;
    if pos < bytes.len() {
        let exp_neg = match bytes[pos] {
            b'+' => {
                pos += 1;
                false
            }
            b'-' => {
                pos += 1;
                true
            }
            _ => {
                return Err(por_err(format!(
                    "unexpected character in base-30 '{token}'"
                )));
            }
        };
        let mut e = 0i32;
        let mut saw_exp = false;
        while pos < bytes.len() {
            if let Some(d) = digit_to_val(bytes[pos]) {
                e = e * 30 + d as i32;
                saw_exp = true;
                pos += 1;
            } else {
                return Err(por_err(format!("invalid base-30 exponent in '{token}'")));
            }
        }
        if !saw_exp {
            return Err(por_err(format!("missing base-30 exponent in '{token}'")));
        }
        exp = if exp_neg { -e } else { e };
    }

    let value = mantissa * 30.0f64.powi(exp - frac_digits);
    Ok(if neg { -value } else { value })
}

/// Encodes a finite `f64` into an SPSS Portable base-30 token (including trailing `/`).
pub fn encode_base30_float(val: f64) -> String {
    if !val.is_finite() {
        return "*/".to_string();
    }
    if val == 0.0 {
        return "0/".to_string();
    }
    let neg = val < 0.0;
    let abs = val.abs();

    // Fast exact integer path when |val| fits cleanly in u64 and has no fraction.
    if abs.fract() == 0.0 && abs < (u64::MAX as f64) {
        let mut n = abs as u64;
        let mut digits = Vec::new();
        while n > 0 {
            digits.push(val_to_digit((n % 30) as u32));
            n /= 30;
        }
        digits.reverse();
        let body: String = digits.into_iter().collect();
        return if neg {
            format!("-{body}/")
        } else {
            format!("{body}/")
        };
    }

    let mut exp = abs.log(30.0).floor() as i32;
    let mut norm = abs / 30.0f64.powi(exp);
    while norm >= 30.0 {
        norm /= 30.0;
        exp += 1;
    }
    while norm < 1.0 && norm > 0.0 {
        norm *= 30.0;
        exp -= 1;
    }

    const PRECISION: usize = 12;
    let mut digits = [0u32; PRECISION];
    let mut rem = norm;
    for slot in &mut digits {
        let d = rem.floor().clamp(0.0, 29.0) as u32;
        *slot = d;
        rem = (rem - f64::from(d)) * 30.0;
    }
    // Round half-up using remaining fraction.
    if rem >= 15.0 {
        let mut carry = 1u32;
        for slot in digits.iter_mut().rev() {
            let sum = *slot + carry;
            if sum >= 30 {
                *slot = sum - 30;
                carry = 1;
            } else {
                *slot = sum;
                carry = 0;
                break;
            }
        }
        if carry > 0 {
            digits.rotate_right(1);
            digits[0] = 1;
            exp += 1;
        }
    }

    let mut len = PRECISION;
    while len > 1 && digits[len - 1] == 0 {
        len -= 1;
    }

    let mut out = String::new();
    if neg {
        out.push('-');
    }

    if exp >= 0 && (exp as usize) < 8 {
        let int_digits = (exp as usize) + 1;
        for d in digits
            .iter()
            .take(len)
            .copied()
            .chain(std::iter::repeat(0))
            .take(int_digits)
        {
            out.push(val_to_digit(d));
        }
        if len > int_digits {
            out.push('.');
            for &d in &digits[int_digits..len] {
                out.push(val_to_digit(d));
            }
        }
    } else {
        out.push(val_to_digit(digits[0]));
        if len > 1 {
            out.push('.');
            for &d in &digits[1..len] {
                out.push(val_to_digit(d));
            }
        }
        if exp != 0 {
            if exp > 0 {
                out.push('+');
                out.push_str(&encode_base30_uint(exp as u64));
            } else {
                out.push('-');
                out.push_str(&encode_base30_uint((-exp) as u64));
            }
        }
    }
    out.push('/');
    out
}

fn encode_base30_uint(mut n: u64) -> String {
    if n == 0 {
        return "0".into();
    }
    let mut chars = Vec::new();
    while n > 0 {
        chars.push(val_to_digit((n % 30) as u32));
        n /= 30;
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn encode_base30_int(v: i64) -> String {
    if v < 0 {
        format!("-{}/", encode_base30_uint(v.unsigned_abs()))
    } else {
        format!("{}/", encode_base30_uint(v as u64))
    }
}

fn encode_por_string(s: &str) -> String {
    format!("{}{}", encode_base30_int(s.len() as i64), s)
}

// ---------------------------------------------------------------------------
// 80-column stream reader & writer
// ---------------------------------------------------------------------------

struct PorStream {
    bytes: Vec<u8>,
    pos: usize,
    trans: [u8; 256],
}

impl PorStream {
    fn from_reader<R: Read>(mut r: R) -> IoResult<Self> {
        let mut raw = Vec::new();
        r.read_to_end(&mut raw)?;
        let logical: Vec<u8> = raw
            .into_iter()
            .filter(|&b| b != b'\r' && b != b'\n')
            .collect();
        if logical.len() < 200 + 256 + 8 {
            return Err(por_err("file too short to contain SPSS Portable header"));
        }

        // Skip 200-byte splash header, inspect 256-byte translation table.
        let mut trans = [0u8; 256];
        for (i, b) in trans.iter_mut().enumerate() {
            *b = i as u8;
        }
        // Check signature at offset 200 + 256 = 456.
        let sig_start = 200 + 256;
        if &logical[sig_start..sig_start + 8] != b"SPSSPORT" {
            return Err(por_err("missing 'SPSSPORT' signature after header"));
        }

        Ok(Self {
            bytes: logical,
            pos: sig_start + 8,
            trans,
        })
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).map(|&b| self.trans[b as usize])
    }

    fn next_byte(&mut self) -> IoResult<u8> {
        let &raw = self
            .bytes
            .get(self.pos)
            .ok_or_else(|| por_err("unexpected end of portable file"))?;
        self.pos += 1;
        Ok(self.trans[raw as usize])
    }

    fn read_token_until_slash(&mut self) -> IoResult<String> {
        let mut out = String::new();
        loop {
            let b = self.next_byte()?;
            if b == b'/' {
                return Ok(out);
            }
            out.push(b as char);
        }
    }

    fn read_int(&mut self) -> IoResult<i64> {
        let tok = self.read_token_until_slash()?;
        let val = decode_base30_float(&tok)?;
        Ok(val.round() as i64)
    }

    fn read_float_or_sysmis(&mut self) -> IoResult<Option<f64>> {
        if self.peek_byte() == Some(b'*') {
            let _ = self.next_byte()?;
            if matches!(self.peek_byte(), Some(b'/') | Some(b'.')) {
                let _ = self.next_byte()?;
            }
            return Ok(None);
        }
        let tok = self.read_token_until_slash()?;
        let val = decode_base30_float(&tok)?;
        Ok(Some(val))
    }

    fn read_string(&mut self) -> IoResult<String> {
        let len = self.read_int()?;
        if len < 0 {
            return Err(por_err("negative portable string length"));
        }
        let mut buf = Vec::with_capacity(len as usize);
        for _ in 0..len {
            buf.push(self.next_byte()?);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }
}

struct PorLineWriter<W: Write> {
    inner: W,
    col: usize,
}

impl<W: Write> PorLineWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, col: 0 }
    }

    fn write_str(&mut self, s: &str) -> IoResult<()> {
        for &b in s.as_bytes() {
            if b == b'\r' || b == b'\n' {
                self.inner.write_all(b" ")?;
            } else {
                self.inner.write_all(&[b])?;
            }
            self.col += 1;
            if self.col == 80 {
                self.inner.write_all(b"\n")?;
                self.col = 0;
            }
        }
        Ok(())
    }

    fn finish(mut self) -> IoResult<()> {
        if self.col > 0 {
            let pad = vec![b' '; 80 - self.col];
            self.inner.write_all(&pad)?;
            self.inner.write_all(b"\n")?;
        }
        self.inner.flush()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Format code helpers (shared with SPSS conventions)
// ---------------------------------------------------------------------------

fn por_code_to_var_type(code: i64, width: usize) -> VariableType {
    match code {
        1 => VariableType::String {
            max_bytes: width.clamp(1, MAX_STRING_BYTES),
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
        33..=37 => VariableType::CustomCurrency {
            id: (code - 32) as u8,
        },
        38 => VariableType::Date {
            format: DateFormat::DdMmYyyy,
        },
        39 => VariableType::Date {
            format: DateFormat::YyyyMmDd,
        },
        _ => VariableType::Numeric,
    }
}

fn var_type_to_por_code(vt: &VariableType) -> i64 {
    match vt {
        VariableType::Numeric => 5,
        VariableType::Comma => 3,
        VariableType::Dot => 4,
        VariableType::Scientific => 17,
        VariableType::Dollar => 2,
        VariableType::CustomCurrency { id } => 32 + i64::from(*id.clamp(&1, &5)),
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
// Public Reader & Writer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct PorVarDef {
    raw_name: String,
    width_type: i64,
    print_type: i64,
    print_width: i64,
    print_dec: i64,
    label: Option<String>,
    discrete_missing_num: Vec<OrderedFloat<f64>>,
    discrete_missing_str: Vec<String>,
    range_low: Option<OrderedFloat<f64>>,
    range_high: Option<OrderedFloat<f64>>,
    has_range: bool,
    value_labels: Vec<(ValueKey, String)>,
}

/// Reads an SPSS Portable (`.por`) file into a [`Dataset`].
pub fn read_por(path: impl AsRef<Path>, dataset_name: Option<&str>) -> IoResult<Dataset> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let mut stream = PorStream::from_reader(BufReader::new(file))?;

    let mut custom_attributes = IndexMap::new();
    let mut vars: Vec<PorVarDef> = Vec::new();
    let mut name_to_idx: HashMap<String, usize> = HashMap::new();
    let mut weight_raw_name: Option<String> = None;

    // Tag '1': format version, creation date, creation time.
    let first_tag = stream.next_byte()?;
    if first_tag != b'1' {
        return Err(por_err(format!(
            "expected initial tag '1', found '{}'",
            first_tag as char
        )));
    }
    let _version = stream.next_byte()?;
    let _cdate = stream.read_string()?;
    let _ctime = stream.read_string()?;

    loop {
        let tag = stream.next_byte()?;
        match tag {
            b'2' => {
                let prod = stream.read_string()?;
                if !prod.trim().is_empty() {
                    custom_attributes.insert("product".into(), prod);
                }
            }
            b'3' => {
                let author = stream.read_string()?;
                if !author.trim().is_empty() {
                    custom_attributes.insert("author".into(), author);
                }
            }
            b'4' => {
                let subprod = stream.read_string()?;
                if !subprod.trim().is_empty() {
                    custom_attributes.insert("file_label".into(), subprod);
                }
            }
            b'5' => {
                let _n_vars = stream.read_int()?;
            }
            b'6' => {
                let _precision = stream.read_int()?;
            }
            b'W' => {
                weight_raw_name = Some(stream.read_string()?);
            }
            b'7' => {
                let width_type = stream.read_int()?;
                let raw_name = stream.read_string()?;
                let print_type = stream.read_int()?;
                let print_width = stream.read_int()?;
                let print_dec = stream.read_int()?;
                let _write_type = stream.read_int()?;
                let _write_width = stream.read_int()?;
                let _write_dec = stream.read_int()?;
                let idx = vars.len();
                name_to_idx.insert(raw_name.clone(), idx);
                vars.push(PorVarDef {
                    raw_name,
                    width_type,
                    print_type,
                    print_width,
                    print_dec,
                    label: None,
                    discrete_missing_num: Vec::new(),
                    discrete_missing_str: Vec::new(),
                    range_low: None,
                    range_high: None,
                    has_range: false,
                    value_labels: Vec::new(),
                });
            }
            b'8' => {
                let last = vars
                    .last_mut()
                    .ok_or_else(|| por_err("tag '8' before any variable"))?;
                if last.width_type == 0 {
                    if let Some(v) = stream.read_float_or_sysmis()? {
                        if v.is_finite() {
                            last.discrete_missing_num.push(OrderedFloat(v));
                        }
                    }
                } else {
                    let s = stream.read_string()?;
                    last.discrete_missing_str.push(s);
                }
            }
            b'9' => {
                let last = vars
                    .last_mut()
                    .ok_or_else(|| por_err("tag '9' before any variable"))?;
                last.has_range = true;
                last.range_low = None;
                last.range_high = stream.read_float_or_sysmis()?.map(OrderedFloat);
            }
            b'A' => {
                let last = vars
                    .last_mut()
                    .ok_or_else(|| por_err("tag 'A' before any variable"))?;
                last.has_range = true;
                last.range_low = stream.read_float_or_sysmis()?.map(OrderedFloat);
                last.range_high = None;
            }
            b'B' => {
                let last = vars
                    .last_mut()
                    .ok_or_else(|| por_err("tag 'B' before any variable"))?;
                last.has_range = true;
                last.range_low = stream.read_float_or_sysmis()?.map(OrderedFloat);
                last.range_high = stream.read_float_or_sysmis()?.map(OrderedFloat);
            }
            b'C' => {
                let last = vars
                    .last_mut()
                    .ok_or_else(|| por_err("tag 'C' before any variable"))?;
                last.label = Some(stream.read_string()?);
            }
            b'D' => {
                let n_vars = stream.read_int()?;
                let mut target_indices = Vec::new();
                for _ in 0..n_vars {
                    let vname = stream.read_string()?;
                    if let Some(&idx) = name_to_idx.get(&vname) {
                        target_indices.push(idx);
                    }
                }
                let is_str = target_indices
                    .first()
                    .is_some_and(|&idx| vars[idx].width_type > 0);
                let n_labels = stream.read_int()?;
                let mut entries = Vec::with_capacity(n_labels.max(0) as usize);
                for _ in 0..n_labels {
                    let key = if is_str {
                        ValueKey::String(stream.read_string()?)
                    } else {
                        let v = stream.read_float_or_sysmis()?.unwrap_or(f64::NAN);
                        ValueKey::num(v)
                    };
                    let lbl = stream.read_string()?;
                    if match &key {
                        ValueKey::Numeric(v) => v.0.is_finite(),
                        ValueKey::String(_) => true,
                    } {
                        entries.push((key, lbl));
                    }
                }
                for idx in target_indices {
                    vars[idx].value_labels.extend(entries.clone());
                }
            }
            b'E' => {
                let n_lines = stream.read_int()?;
                let mut docs = Vec::new();
                for _ in 0..n_lines {
                    docs.push(stream.read_string()?);
                }
                if !docs.is_empty() {
                    custom_attributes.insert("documents".into(), docs.join("\n"));
                }
            }
            b'F' => break,
            b'Z' => break,
            other => {
                return Err(por_err(format!(
                    "unexpected portable tag '{}'",
                    other as char
                )));
            }
        }
    }

    // Read data rows until 'Z' or EOF.
    let mut num_cols: Vec<Vec<Option<f64>>> = vec![Vec::new(); vars.len()];
    let mut str_cols: Vec<Vec<String>> = vec![Vec::new(); vars.len()];

    loop {
        match stream.peek_byte() {
            None | Some(b'Z') => break,
            _ => {}
        }
        if vars.is_empty() {
            break;
        }
        for (vi, v) in vars.iter().enumerate() {
            if v.width_type == 0 {
                let val = stream.read_float_or_sysmis()?;
                num_cols[vi].push(val);
            } else {
                let s = stream.read_string()?;
                str_cols[vi].push(s);
            }
        }
    }

    let raw_names: Vec<String> = vars.iter().map(|v| v.raw_name.clone()).collect();
    let sanitized = sanitize_column_names(&raw_names);

    let mut df_cols: Vec<Column> = Vec::with_capacity(vars.len());
    let mut variables: IndexMap<String, VariableMetadata> = IndexMap::with_capacity(vars.len());
    let mut raw_to_san: HashMap<String, String> = HashMap::new();

    for (vi, (vdef, san)) in vars.iter().zip(sanitized.iter()).enumerate() {
        raw_to_san.insert(vdef.raw_name.clone(), san.name.clone());
        let var_type = if vdef.width_type > 0 {
            VariableType::String {
                max_bytes: (vdef.width_type as usize).clamp(1, MAX_STRING_BYTES),
            }
        } else {
            por_code_to_var_type(vdef.print_type, vdef.print_width.max(1) as usize)
        };

        let col = if var_type.is_string() {
            Column::from(Series::new(
                PlSmallStr::from(san.name.as_str()),
                str_cols[vi].as_slice(),
            ))
        } else if matches!(var_type, VariableType::Date { .. }) {
            match var_type {
                VariableType::Date {
                    format: DateFormat::TimeHhMmSs,
                } => Column::from(Series::new(
                    PlSmallStr::from(san.name.as_str()),
                    num_cols[vi].as_slice(),
                )),
                VariableType::Date {
                    format: DateFormat::DateTimeDdMmmYyyyHhMmSs | DateFormat::IsoDateTime,
                } => {
                    let ms: Vec<Option<i64>> = num_cols[vi]
                        .iter()
                        .map(|opt| {
                            opt.map(|s| ((s - SPSS_EPOCH_OFFSET_SECS) * 1000.0).round() as i64)
                        })
                        .collect();
                    let s = Series::new(PlSmallStr::from(san.name.as_str()), ms)
                        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))?;
                    Column::from(s)
                }
                _ => {
                    let days: Vec<Option<i32>> = num_cols[vi]
                        .iter()
                        .map(|opt| {
                            opt.map(|s| ((s - SPSS_EPOCH_OFFSET_SECS) / 86_400.0).round() as i32)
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
                num_cols[vi].as_slice(),
            ))
        };
        df_cols.push(col);

        let mut meta = match &var_type {
            VariableType::String { max_bytes } => {
                VariableMetadata::new_string(&san.name, *max_bytes)?
            }
            VariableType::Date { format } => VariableMetadata::new_date(&san.name, *format)?,
            _ => {
                let mut m = VariableMetadata::new_numeric(&san.name)?;
                m.var_type = var_type.clone();
                m.width = (vdef.print_width as u32).clamp(1, 40);
                m.decimals = (vdef.print_dec as u8).min(16);
                if u32::from(m.decimals) >= m.width
                    && !matches!(m.var_type, VariableType::Scientific)
                {
                    m.width = (u32::from(m.decimals) + 1).min(40);
                }
                m
            }
        };
        meta.label = vdef.label.clone().or_else(|| san.original_label.clone());
        for (k, lbl) in &vdef.value_labels {
            meta.value_labels.insert(k.clone(), lbl.clone());
        }

        if var_type.is_string() {
            if !vdef.discrete_missing_str.is_empty() {
                let mut ms = vdef.discrete_missing_str.clone();
                ms.truncate(3);
                let mv = MissingValues::DiscreteString(ms);
                if mv.validate(&meta.var_type).is_ok() {
                    meta.missing_values = mv;
                }
            }
        } else if vdef.has_range {
            let mv = MissingValues::RangeNumeric {
                low: vdef.range_low,
                high: vdef.range_high,
                discrete: vdef.discrete_missing_num.first().copied(),
            };
            if mv.validate(&meta.var_type).is_ok() {
                meta.missing_values = mv;
            }
        } else if !vdef.discrete_missing_num.is_empty() {
            let mut ms = vdef.discrete_missing_num.clone();
            ms.truncate(3);
            let mv = MissingValues::DiscreteNumeric(ms);
            if mv.validate(&meta.var_type).is_ok() {
                meta.missing_values = mv;
            }
        }

        variables.insert(san.name.clone(), meta);
    }

    let row_len = df_cols.first().map_or(0, Column::len);
    let df = if df_cols.is_empty() {
        DataFrame::empty()
    } else {
        DataFrame::new(row_len, df_cols)?
    };

    let weight_variable = weight_raw_name.and_then(|r| raw_to_san.get(&r).cloned());
    let ds_name = dataset_name
        .map(str::to_string)
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "DataSet1".into());

    Dataset::from_parts(DatasetParts {
        name: ds_name,
        file_path: Some(path.to_path_buf()),
        df,
        variables,
        multiple_response_sets: IndexMap::new(),
        weight_variable,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes,
    })
    .map_err(IoError::from)
}

/// Writes a [`Dataset`] to an SPSS Portable (`.por`) file.
pub fn write_por(dataset: &Dataset, path: impl AsRef<Path>, apply_filter: bool) -> IoResult<()> {
    let file = File::create(path.as_ref())?;
    let mut w = PorLineWriter::new(BufWriter::new(file));

    // 200-byte splash header (5 blocks of 40 spaces/ASCII).
    let splash = "ASCII SPSS PORT FILE                    ";
    for _ in 0..5 {
        w.write_str(splash)?;
    }

    // 256-byte character translation table (standard ASCII identity mapping for printable range).
    let mut table = String::with_capacity(256);
    for i in 0u8..=255u8 {
        if i.is_ascii_graphic() || i == b' ' {
            table.push(i as char);
        } else {
            table.push(' ');
        }
    }
    w.write_str(&table)?;
    w.write_str("SPSSPORT")?;

    // Tag '1': version, date, time.
    let now = Utc::now();
    w.write_str("1A")?;
    w.write_str(&encode_por_string(&now.format("%Y%m%d").to_string()))?;
    w.write_str(&encode_por_string(&now.format("%H%M%S").to_string()))?;

    // Tag '2': product.
    w.write_str("2")?;
    w.write_str(&encode_por_string("StatNova Portable Writer"))?;

    // Tag '4': file label if present.
    if let Some(fl) = dataset.custom_attributes.get("file_label") {
        w.write_str("4")?;
        w.write_str(&encode_por_string(fl))?;
    }

    // Tag '5': var count, Tag '6': precision.
    w.write_str("5")?;
    w.write_str(&encode_base30_int(dataset.var_count() as i64))?;
    w.write_str("6")?;
    w.write_str(&encode_base30_int(11))?;

    // Variable definitions (Tag '7', '8', '9'/'A'/'B', 'C').
    for (name, meta) in dataset.variables() {
        let width_type = match meta.var_type {
            VariableType::String { max_bytes } => max_bytes as i64,
            _ => 0,
        };
        let fmt_code = var_type_to_por_code(&meta.var_type);
        w.write_str("7")?;
        w.write_str(&encode_base30_int(width_type))?;
        w.write_str(&encode_por_string(name))?;
        w.write_str(&encode_base30_int(fmt_code))?;
        w.write_str(&encode_base30_int(i64::from(meta.width)))?;
        w.write_str(&encode_base30_int(i64::from(meta.decimals)))?;
        w.write_str(&encode_base30_int(fmt_code))?;
        w.write_str(&encode_base30_int(i64::from(meta.width)))?;
        w.write_str(&encode_base30_int(i64::from(meta.decimals)))?;

        match &meta.missing_values {
            MissingValues::DiscreteNumeric(vals) => {
                for v in vals {
                    w.write_str("8")?;
                    w.write_str(&encode_base30_float(v.0))?;
                }
            }
            MissingValues::DiscreteString(vals) => {
                for s in vals {
                    w.write_str("8")?;
                    w.write_str(&encode_por_string(s))?;
                }
            }
            MissingValues::RangeNumeric {
                low,
                high,
                discrete,
            } => {
                match (low, high) {
                    (None, Some(hi)) => {
                        w.write_str("9")?;
                        w.write_str(&encode_base30_float(hi.0))?;
                    }
                    (Some(lo), None) => {
                        w.write_str("A")?;
                        w.write_str(&encode_base30_float(lo.0))?;
                    }
                    (Some(lo), Some(hi)) => {
                        w.write_str("B")?;
                        w.write_str(&encode_base30_float(lo.0))?;
                        w.write_str(&encode_base30_float(hi.0))?;
                    }
                    (None, None) => {}
                }
                if let Some(d) = discrete {
                    w.write_str("8")?;
                    w.write_str(&encode_base30_float(d.0))?;
                }
            }
            MissingValues::None => {}
        }

        if let Some(lbl) = &meta.label {
            w.write_str("C")?;
            w.write_str(&encode_por_string(lbl))?;
        }
    }

    if let Some(wt) = dataset.weight_variable() {
        w.write_str("W")?;
        w.write_str(&encode_por_string(wt))?;
    }

    // Value labels (Tag 'D').
    for (name, meta) in dataset.variables() {
        if meta.value_labels.is_empty() {
            continue;
        }
        w.write_str("D")?;
        w.write_str(&encode_base30_int(1))?;
        w.write_str(&encode_por_string(name))?;
        w.write_str(&encode_base30_int(meta.value_labels.len() as i64))?;
        for (k, lbl) in meta.value_labels.iter() {
            match k {
                ValueKey::Numeric(v) => w.write_str(&encode_base30_float(v.0))?,
                ValueKey::String(s) => w.write_str(&encode_por_string(s))?,
            }
            w.write_str(&encode_por_string(lbl))?;
        }
    }

    // Documents (Tag 'E').
    if let Some(docs) = dataset.custom_attributes.get("documents") {
        let lines: Vec<&str> = docs.lines().collect();
        if !lines.is_empty() {
            w.write_str("E")?;
            w.write_str(&encode_base30_int(lines.len() as i64))?;
            for line in lines {
                w.write_str(&encode_por_string(line))?;
            }
        }
    }

    // Data section (Tag 'F' ... 'Z').
    w.write_str("F")?;
    let active_indices: Vec<usize> = if apply_filter && dataset.filter_variable().is_some() {
        dataset
            .active_row_mask()?
            .into_iter()
            .enumerate()
            .filter_map(|(i, keep)| if keep { Some(i) } else { None })
            .collect()
    } else {
        (0..dataset.row_count()).collect()
    };

    enum ColExtract {
        Num(Vec<Option<f64>>),
        Str(Vec<Option<String>>),
    }
    let mut cols = Vec::with_capacity(dataset.var_count());
    for (name, meta) in dataset.variables() {
        if meta.var_type.is_string() {
            cols.push(ColExtract::Str(
                dataset.extract_valid_str(name, true, false)?,
            ));
        } else {
            cols.push(ColExtract::Num(
                dataset.extract_valid_f64(name, true, false)?,
            ));
        }
    }

    for &r in &active_indices {
        for c in &cols {
            match c {
                ColExtract::Num(vals) => match vals[r] {
                    Some(v) if v.is_finite() => w.write_str(&encode_base30_float(v))?,
                    _ => w.write_str("*/")?,
                },
                ColExtract::Str(vals) => {
                    let s = vals[r].as_deref().unwrap_or("");
                    w.write_str(&encode_por_string(s))?;
                }
            }
        }
    }
    w.write_str("Z")?;
    w.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base30_roundtrips_numbers() {
        for v in [
            0.0,
            1.0,
            -9.0,
            42.0,
            12.75,
            -0.0005,
            123456.789,
            1e12,
            SPSS_EPOCH_OFFSET_SECS,
        ] {
            let enc = encode_base30_float(v);
            let dec = decode_base30_float(enc.trim_end_matches('/')).unwrap();
            let tol = (v.abs() * 1e-12).max(1e-12);
            assert!((dec - v).abs() <= tol, "v={v}, enc={enc}, dec={dec}");
        }
    }
}
