//! Pure-Rust readers and writers for external statistical formats:
//! * Stata `.dta` (format releases 117 / 118 / 119): full reader & writer
//! * SAS `.sas7bdat`: Pure-Rust reader (32/64-bit, LE/BE, uncompressed & RLE `SASYZCRL`)

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use byteorder::{BigEndian, ByteOrder, LittleEndian, ReadBytesExt, WriteBytesExt};
use chrono::Utc;
use indexmap::IndexMap;
use polars::prelude::{Column, DataFrame, NamedFrom, PlSmallStr, Series};
use stat_core::dataset::{Dataset, DatasetParts};
use stat_core::metadata::{SplitFileConfig, ValueKey, VariableMetadata};

use crate::error::{IoError, IoResult};
use crate::sanitize::sanitize_column_names;

// ===========================================================================
// Stata .dta (releases 117 / 118 / 119)
// ===========================================================================

const STATA_DOUBLE_MISSING: f64 = 8.988_465_674_311_58e307;
const STATA_FLOAT_MISSING: f32 = 1.701_411_7e38;
const STATA_LONG_MISSING: i32 = 2_147_483_621;
const STATA_INT_MISSING: i16 = 32_741;
const STATA_BYTE_MISSING: i8 = 101;

fn dta_err(detail: impl Into<String>) -> IoError {
    IoError::CorruptedFile {
        format: "DTA".into(),
        detail: detail.into(),
    }
}

fn read_tag_bytes<R: Read>(r: &mut R, tag: &[u8]) -> IoResult<()> {
    let mut buf = vec![0u8; tag.len()];
    r.read_exact(&mut buf)?;
    if buf != tag {
        return Err(dta_err(format!(
            "expected tag {:?}, found {:?}",
            String::from_utf8_lossy(tag),
            String::from_utf8_lossy(&buf)
        )));
    }
    Ok(())
}

fn extract_xml_tag(haystack: &[u8], open: &[u8], close: &[u8]) -> Option<Vec<u8>> {
    let start = haystack.windows(open.len()).position(|w| w == open)? + open.len();
    let rel_end = haystack[start..]
        .windows(close.len())
        .position(|w| w == close)?;
    Some(haystack[start..start + rel_end].to_vec())
}

fn read_c_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn write_fixed_c_str<W: Write>(w: &mut W, s: &str, len: usize) -> IoResult<()> {
    let mut buf = vec![0u8; len];
    let b = s.as_bytes();
    let n = b.len().min(len.saturating_sub(1));
    buf[..n].copy_from_slice(&b[..n]);
    w.write_all(&buf)?;
    Ok(())
}

fn dta_read_u16<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<u16> {
    if is_le {
        r.read_u16::<LittleEndian>()
    } else {
        r.read_u16::<BigEndian>()
    }
}

fn dta_read_i16<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<i16> {
    if is_le {
        r.read_i16::<LittleEndian>()
    } else {
        r.read_i16::<BigEndian>()
    }
}

fn dta_read_u32<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<u32> {
    if is_le {
        r.read_u32::<LittleEndian>()
    } else {
        r.read_u32::<BigEndian>()
    }
}

fn dta_read_i32<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<i32> {
    if is_le {
        r.read_i32::<LittleEndian>()
    } else {
        r.read_i32::<BigEndian>()
    }
}

fn dta_read_u64<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<u64> {
    if is_le {
        r.read_u64::<LittleEndian>()
    } else {
        r.read_u64::<BigEndian>()
    }
}

fn dta_read_f32<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<f32> {
    if is_le {
        r.read_f32::<LittleEndian>()
    } else {
        r.read_f32::<BigEndian>()
    }
}

fn dta_read_f64<R: Read>(r: &mut R, is_le: bool) -> std::io::Result<f64> {
    if is_le {
        r.read_f64::<LittleEndian>()
    } else {
        r.read_f64::<BigEndian>()
    }
}

/// Reads a Stata `.dta` (formats 117, 118, 119) file into a [`Dataset`].
pub fn read_dta(path: impl AsRef<Path>, dataset_name: Option<&str>) -> IoResult<Dataset> {
    let path = path.as_ref();
    let mut raw = Vec::new();
    BufReader::new(File::open(path)?).read_to_end(&mut raw)?;

    if !raw.starts_with(b"<stata_dta>") {
        return Err(dta_err(
            "missing <stata_dta> header (only formats 117-119 are supported)",
        ));
    }

    let hdr = extract_xml_tag(&raw, b"<header>", b"</header>")
        .ok_or_else(|| dta_err("missing <header> section"))?;
    let rel_bytes = extract_xml_tag(&hdr, b"<release>", b"</release>")
        .ok_or_else(|| dta_err("missing <release> tag"))?;
    let release: u16 = String::from_utf8_lossy(&rel_bytes)
        .trim()
        .parse()
        .map_err(|_| dta_err("invalid Stata release number"))?;
    if !matches!(release, 117..=119) {
        return Err(IoError::UnsupportedFormat(format!(
            "unsupported Stata .dta release {release} (supported: 117, 118, 119)"
        )));
    }

    let bo_bytes = extract_xml_tag(&hdr, b"<byteorder>", b"</byteorder>")
        .ok_or_else(|| dta_err("missing <byteorder> tag"))?;
    let is_le = match String::from_utf8_lossy(&bo_bytes).trim() {
        "LSF" => true,
        "MSF" => false,
        other => return Err(dta_err(format!("invalid byteorder '{other}'"))),
    };

    let k_bytes = extract_xml_tag(&hdr, b"<K>", b"</K>")
        .ok_or_else(|| dta_err("missing <K> variable count"))?;
    let mut k_cur = Cursor::new(&k_bytes);
    let n_vars = if release == 119 {
        dta_read_u32(&mut k_cur, is_le)? as usize
    } else {
        dta_read_u16(&mut k_cur, is_le)? as usize
    };

    let n_bytes = extract_xml_tag(&hdr, b"<N>", b"</N>")
        .ok_or_else(|| dta_err("missing <N> observation count"))?;
    let mut n_cur = Cursor::new(&n_bytes);
    let n_rows = if release == 117 {
        dta_read_u32(&mut n_cur, is_le)? as usize
    } else {
        dta_read_u64(&mut n_cur, is_le)? as usize
    };

    let mut custom_attributes = IndexMap::new();
    if let Some(lbl_block) = extract_xml_tag(&hdr, b"<label>", b"</label>") {
        if let Some((&len_b, rest)) = lbl_block.split_first() {
            let take = usize::from(len_b).min(rest.len());
            let lbl = String::from_utf8_lossy(&rest[..take]).into_owned();
            if !lbl.trim().is_empty() {
                custom_attributes.insert("file_label".into(), lbl);
            }
        }
    }

    // Use <map> offsets if present (much faster and exact for binary <data> containing arbitrary bytes).
    let map_bytes = extract_xml_tag(&raw, b"<map>", b"</map>")
        .ok_or_else(|| dta_err("missing <map> offset table"))?;
    if map_bytes.len() < 14 * 8 {
        return Err(dta_err("truncated <map> offset table"));
    }
    let mut map_cur = Cursor::new(&map_bytes);
    let mut offsets = [0u64; 14];
    for slot in &mut offsets {
        *slot = dta_read_u64(&mut map_cur, is_le)?;
    }

    // Map indices in Stata 117-119:
    // 2: <variable_types>, 3: <varnames>, 4: <sortlist>, 5: <formats>,
    // 6: <value_label_names>, 7: <variable_labels>, 8: <characteristics>,
    // 9: <data>, 10: <strls>, 11: <value_labels>
    let varname_stride = if release == 117 { 33usize } else { 129usize };
    let vlabel_stride = if release == 117 { 81usize } else { 321usize };

    let mut cur = Cursor::new(&raw);

    // Variable types.
    cur.seek(SeekFrom::Start(offsets[2]))?;
    read_tag_bytes(&mut cur, b"<variable_types>")?;
    let mut var_types = Vec::with_capacity(n_vars);
    for _ in 0..n_vars {
        var_types.push(dta_read_u16(&mut cur, is_le)?);
    }

    // Variable names.
    cur.seek(SeekFrom::Start(offsets[3]))?;
    read_tag_bytes(&mut cur, b"<varnames>")?;
    let mut raw_names = Vec::with_capacity(n_vars);
    for _ in 0..n_vars {
        let mut buf = vec![0u8; varname_stride];
        cur.read_exact(&mut buf)?;
        raw_names.push(read_c_string(&buf));
    }

    // Value label names.
    cur.seek(SeekFrom::Start(offsets[6]))?;
    read_tag_bytes(&mut cur, b"<value_label_names>")?;
    let mut val_label_names = Vec::with_capacity(n_vars);
    for _ in 0..n_vars {
        let mut buf = vec![0u8; varname_stride];
        cur.read_exact(&mut buf)?;
        val_label_names.push(read_c_string(&buf));
    }

    // Variable labels.
    cur.seek(SeekFrom::Start(offsets[7]))?;
    read_tag_bytes(&mut cur, b"<variable_labels>")?;
    let mut var_labels = Vec::with_capacity(n_vars);
    for _ in 0..n_vars {
        let mut buf = vec![0u8; vlabel_stride];
        cur.read_exact(&mut buf)?;
        let lbl = read_c_string(&buf);
        var_labels.push(if lbl.is_empty() { None } else { Some(lbl) });
    }

    // Read <strls> if any strL column exists.
    let mut strls: HashMap<(u32, u64), String> = HashMap::new();
    if offsets[10] > 0 && (offsets[10] as usize) < raw.len() {
        cur.seek(SeekFrom::Start(offsets[10]))?;
        if read_tag_bytes(&mut cur, b"<strls>").is_ok() {
            loop {
                let mut gso = [0u8; 3];
                if cur.read_exact(&mut gso).is_err() || &gso != b"GSO" {
                    break;
                }
                let v = dta_read_u32(&mut cur, is_le)?;
                let o = dta_read_u64(&mut cur, is_le)?;
                let t = cur.read_u8()?;
                let len = dta_read_u32(&mut cur, is_le)?;
                let mut payload = vec![0u8; len as usize];
                cur.read_exact(&mut payload)?;
                if t == 130 {
                    // ASCII/UTF-8 null-terminated.
                    strls.insert((v, o), read_c_string(&payload));
                } else {
                    strls.insert((v, o), String::from_utf8_lossy(&payload).into_owned());
                }
            }
        }
    }

    // Read <data>.
    cur.seek(SeekFrom::Start(offsets[9]))?;
    read_tag_bytes(&mut cur, b"<data>")?;
    enum ColBuf {
        Num(Vec<Option<f64>>),
        Str(Vec<String>),
    }
    let mut cols: Vec<ColBuf> = var_types
        .iter()
        .map(|&vt| {
            if (1..=2045).contains(&vt) || vt == 32768 {
                ColBuf::Str(Vec::with_capacity(n_rows))
            } else {
                ColBuf::Num(Vec::with_capacity(n_rows))
            }
        })
        .collect();

    for _row in 0..n_rows {
        for (vi, &vt) in var_types.iter().enumerate() {
            match &mut cols[vi] {
                ColBuf::Num(vec) => {
                    let val = match vt {
                        65530 => {
                            let v = dta_read_f64(&mut cur, is_le)?;
                            if v.is_finite() && v < STATA_DOUBLE_MISSING {
                                Some(v)
                            } else {
                                None
                            }
                        }
                        65529 => {
                            let v = dta_read_f32(&mut cur, is_le)?;
                            if v.is_finite() && v < STATA_FLOAT_MISSING {
                                Some(f64::from(v))
                            } else {
                                None
                            }
                        }
                        65528 => {
                            let v = dta_read_i32(&mut cur, is_le)?;
                            if v < STATA_LONG_MISSING {
                                Some(f64::from(v))
                            } else {
                                None
                            }
                        }
                        65527 => {
                            let v = dta_read_i16(&mut cur, is_le)?;
                            if v < STATA_INT_MISSING {
                                Some(f64::from(v))
                            } else {
                                None
                            }
                        }
                        65526 => {
                            let v = cur.read_i8()?;
                            if v < STATA_BYTE_MISSING {
                                Some(f64::from(v))
                            } else {
                                None
                            }
                        }
                        other => {
                            return Err(dta_err(format!("unknown numeric Stata type {other}")))
                        }
                    };
                    vec.push(val);
                }
                ColBuf::Str(vec) => {
                    if vt == 32768 {
                        let v = dta_read_u32(&mut cur, is_le)?;
                        let o = dta_read_u32(&mut cur, is_le)?; // 32-bit or 48-bit in 118+
                        let _ = o;
                        let s = strls.get(&(v, u64::from(o))).cloned().unwrap_or_default();
                        vec.push(s);
                    } else {
                        let mut buf = vec![0u8; vt as usize];
                        cur.read_exact(&mut buf)?;
                        vec.push(read_c_string(&buf));
                    }
                }
            }
        }
    }

    // Read <value_labels>.
    let mut label_tables: HashMap<String, Vec<(i32, String)>> = HashMap::new();
    if offsets[11] > 0 && (offsets[11] as usize) < raw.len() {
        cur.seek(SeekFrom::Start(offsets[11]))?;
        if read_tag_bytes(&mut cur, b"<value_labels>").is_ok() {
            loop {
                let mut tag4 = [0u8; 5];
                if cur.read_exact(&mut tag4).is_err() || &tag4 != b"<lbl>" {
                    break;
                }
                let _block_len = dta_read_u32(&mut cur, is_le)?;
                let mut lname_buf = vec![0u8; varname_stride];
                cur.read_exact(&mut lname_buf)?;
                let lname = read_c_string(&lname_buf);
                let mut pad3 = [0u8; 3];
                cur.read_exact(&mut pad3)?;

                let n = dta_read_u32(&mut cur, is_le)? as usize;
                let txtlen = dta_read_u32(&mut cur, is_le)? as usize;
                let mut offs = Vec::with_capacity(n);
                for _ in 0..n {
                    offs.push(dta_read_u32(&mut cur, is_le)? as usize);
                }
                let mut vals = Vec::with_capacity(n);
                for _ in 0..n {
                    vals.push(dta_read_i32(&mut cur, is_le)?);
                }
                let mut txt = vec![0u8; txtlen];
                cur.read_exact(&mut txt)?;
                let _ = read_tag_bytes(&mut cur, b"</lbl>");

                let mut pairs = Vec::with_capacity(n);
                for (val, off) in vals.into_iter().zip(offs) {
                    if off < txt.len() {
                        pairs.push((val, read_c_string(&txt[off..])));
                    }
                }
                label_tables.insert(lname, pairs);
            }
        }
    }

    let sanitized = sanitize_column_names(&raw_names);
    let mut df_cols = Vec::with_capacity(n_vars);
    let mut variables = IndexMap::with_capacity(n_vars);

    for (vi, san) in sanitized.iter().enumerate() {
        let col = match &cols[vi] {
            ColBuf::Num(v) => Column::from(Series::new(
                PlSmallStr::from(san.name.as_str()),
                v.as_slice(),
            )),
            ColBuf::Str(v) => Column::from(Series::new(
                PlSmallStr::from(san.name.as_str()),
                v.as_slice(),
            )),
        };
        df_cols.push(col);

        let mut meta = match &cols[vi] {
            ColBuf::Num(_) => VariableMetadata::new_numeric(&san.name)?,
            ColBuf::Str(v) => {
                let width = v.iter().map(String::len).max().unwrap_or(1).max(1);
                VariableMetadata::new_string(&san.name, width)?
            }
        };
        meta.label = var_labels[vi]
            .clone()
            .or_else(|| san.original_label.clone());

        if let Some(pairs) = label_tables.get(&val_label_names[vi]) {
            if meta.var_type.is_numeric() {
                for (val, lbl) in pairs {
                    meta.value_labels
                        .insert(ValueKey::num(f64::from(*val)), lbl.clone());
                }
            }
        }
        variables.insert(san.name.clone(), meta);
    }

    let df = if df_cols.is_empty() {
        DataFrame::empty()
    } else {
        DataFrame::new(n_rows, df_cols)?
    };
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
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes,
    })
    .map_err(IoError::from)
}

/// Writes a [`Dataset`] to a Stata `.dta` (format release 118, little-endian) file.
pub fn write_dta(dataset: &Dataset, path: impl AsRef<Path>, apply_filter: bool) -> IoResult<()> {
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

    enum ColData {
        Num(Vec<Option<f64>>),
        Str { width: usize, rows: Vec<String> },
    }
    let var_names = dataset.variable_names();
    let mut cols = Vec::with_capacity(var_names.len());
    for &name in &var_names {
        let meta = dataset
            .get_variable(name)
            .ok_or_else(|| dta_err("missing variable metadata"))?;
        if meta.var_type.is_string() {
            let vals = dataset.extract_valid_str(name, true, false)?;
            let mut rows = Vec::with_capacity(active_indices.len());
            let mut max_w = 1usize;
            for &r in &active_indices {
                let s = vals[r].as_deref().unwrap_or("").to_string();
                max_w = max_w.max(s.len());
                rows.push(s);
            }
            cols.push(ColData::Str {
                width: max_w.min(2045),
                rows,
            });
        } else {
            let vals = dataset.extract_valid_f64(name, true, false)?;
            let mut rows = Vec::with_capacity(active_indices.len());
            for &r in &active_indices {
                rows.push(vals[r]);
            }
            cols.push(ColData::Num(rows));
        }
    }

    let file = File::create(path.as_ref())?;
    let mut w = BufWriter::new(file);
    let mut map = [0u64; 14];

    // 0: <stata_dta>
    map[0] = 0;
    w.write_all(b"<stata_dta><header><release>118</release><byteorder>LSF</byteorder><K>")?;
    w.write_u16::<LittleEndian>(var_names.len() as u16)?;
    w.write_all(b"</K><N>")?;
    w.write_u64::<LittleEndian>(active_indices.len() as u64)?;
    w.write_all(b"</N><label>")?;
    let fl = dataset
        .custom_attributes
        .get("file_label")
        .map(String::as_str)
        .unwrap_or("");
    let fl_bytes = fl.as_bytes();
    let fl_len = fl_bytes.len().min(80);
    w.write_u8(fl_len as u8)?;
    w.write_all(&fl_bytes[..fl_len])?;
    w.write_all(b"</label><timestamp>")?;
    let ts = Utc::now().format("%d %b %Y %H:%M").to_string();
    let mut ts_buf = [b' '; 17];
    ts_buf[..ts.len().min(17)].copy_from_slice(&ts.as_bytes()[..ts.len().min(17)]);
    w.write_u8(17)?;
    w.write_all(&ts_buf)?;
    w.write_all(b"</timestamp></header>")?;

    // 1: <map>
    w.flush()?;
    map[1] = w.stream_position()?;
    w.write_all(b"<map>")?;
    let map_data_ofs = w.stream_position()?;
    w.write_all(&[0u8; 14 * 8])?;
    w.write_all(b"</map>")?;

    // 2: <variable_types>
    w.flush()?;
    map[2] = w.stream_position()?;
    w.write_all(b"<variable_types>")?;
    for c in &cols {
        match c {
            ColData::Num(_) => w.write_u16::<LittleEndian>(65530)?,
            ColData::Str { width, .. } => w.write_u16::<LittleEndian>(*width as u16)?,
        }
    }
    w.write_all(b"</variable_types>")?;

    // 3: <varnames>
    w.flush()?;
    map[3] = w.stream_position()?;
    w.write_all(b"<varnames>")?;
    for &name in &var_names {
        write_fixed_c_str(&mut w, name, 129)?;
    }
    w.write_all(b"</varnames>")?;

    // 4: <sortlist>
    w.flush()?;
    map[4] = w.stream_position()?;
    w.write_all(b"<sortlist>")?;
    for _ in 0..=var_names.len() {
        w.write_u16::<LittleEndian>(0)?;
    }
    w.write_all(b"</sortlist>")?;

    // 5: <formats>
    w.flush()?;
    map[5] = w.stream_position()?;
    w.write_all(b"<formats>")?;
    for c in &cols {
        match c {
            ColData::Num(_) => write_fixed_c_str(&mut w, "%9.0g", 57)?,
            ColData::Str { width, .. } => write_fixed_c_str(&mut w, &format!("%{width}s"), 57)?,
        }
    }
    w.write_all(b"</formats>")?;

    // 6: <value_label_names>
    w.flush()?;
    map[6] = w.stream_position()?;
    w.write_all(b"<value_label_names>")?;
    let mut lbl_tables: Vec<(String, Vec<(i32, String)>)> = Vec::new();
    for &name in &var_names {
        let meta = dataset
            .get_variable(name)
            .ok_or_else(|| dta_err("missing variable metadata"))?;
        let int_labels: Vec<(i32, String)> = if meta.var_type.is_numeric() {
            meta.value_labels
                .iter()
                .filter_map(|(k, lbl)| match k {
                    ValueKey::Numeric(v)
                        if v.0.fract() == 0.0
                            && v.0 >= f64::from(i32::MIN)
                            && v.0 <= f64::from(i32::MAX) =>
                    {
                        Some((v.0 as i32, lbl.to_string()))
                    }
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        if int_labels.is_empty() {
            write_fixed_c_str(&mut w, "", 129)?;
        } else {
            let tbl_name = format!("L_{name}");
            write_fixed_c_str(&mut w, &tbl_name, 129)?;
            lbl_tables.push((tbl_name, int_labels));
        }
    }
    w.write_all(b"</value_label_names>")?;

    // 7: <variable_labels>
    w.flush()?;
    map[7] = w.stream_position()?;
    w.write_all(b"<variable_labels>")?;
    for &name in &var_names {
        let lbl = dataset
            .get_variable(name)
            .and_then(|m| m.label.as_deref())
            .unwrap_or("");
        write_fixed_c_str(&mut w, lbl, 321)?;
    }
    w.write_all(b"</variable_labels>")?;

    // 8: <characteristics>
    w.flush()?;
    map[8] = w.stream_position()?;
    w.write_all(b"<characteristics></characteristics>")?;

    // 9: <data>
    w.flush()?;
    map[9] = w.stream_position()?;
    w.write_all(b"<data>")?;
    for r in 0..active_indices.len() {
        for c in &cols {
            match c {
                ColData::Num(vals) => {
                    let v = vals[r]
                        .filter(|x| x.is_finite())
                        .unwrap_or(STATA_DOUBLE_MISSING);
                    w.write_f64::<LittleEndian>(v)?;
                }
                ColData::Str { width, rows } => {
                    let mut buf = vec![0u8; *width];
                    let b = rows[r].as_bytes();
                    let n = b.len().min(*width);
                    buf[..n].copy_from_slice(&b[..n]);
                    w.write_all(&buf)?;
                }
            }
        }
    }
    w.write_all(b"</data>")?;

    // 10: <strls>
    w.flush()?;
    map[10] = w.stream_position()?;
    w.write_all(b"<strls></strls>")?;

    // 11: <value_labels>
    w.flush()?;
    map[11] = w.stream_position()?;
    w.write_all(b"<value_labels>")?;
    for (tbl_name, mut pairs) in lbl_tables {
        pairs.sort_by_key(|(v, _)| *v);
        let mut txt = Vec::new();
        let mut offs = Vec::with_capacity(pairs.len());
        let mut vals = Vec::with_capacity(pairs.len());
        for (v, lbl) in &pairs {
            offs.push(txt.len() as u32);
            txt.extend_from_slice(lbl.as_bytes());
            txt.push(0);
            vals.push(*v);
        }
        let block_len = 8 + pairs.len() * 8 + txt.len();
        w.write_all(b"<lbl>")?;
        w.write_u32::<LittleEndian>(block_len as u32)?;
        write_fixed_c_str(&mut w, &tbl_name, 129)?;
        w.write_all(&[0u8; 3])?;
        w.write_u32::<LittleEndian>(pairs.len() as u32)?;
        w.write_u32::<LittleEndian>(txt.len() as u32)?;
        for off in offs {
            w.write_u32::<LittleEndian>(off)?;
        }
        for v in vals {
            w.write_i32::<LittleEndian>(v)?;
        }
        w.write_all(&txt)?;
        w.write_all(b"</lbl>")?;
    }
    w.write_all(b"</value_labels>")?;

    // 12: </stata_dta>, 13: total file length.
    w.flush()?;
    map[12] = w.stream_position()?;
    w.write_all(b"</stata_dta>")?;
    w.flush()?;
    map[13] = w.stream_position()?;

    // Patch <map>.
    w.seek(SeekFrom::Start(map_data_ofs))?;
    for ofs in map {
        w.write_u64::<LittleEndian>(ofs)?;
    }
    w.flush()?;
    Ok(())
}

// ===========================================================================
// SAS .sas7bdat Pure-Rust Reader
// ===========================================================================

/// Standard 32-byte SAS7BDAT file magic header.
pub const SAS7BDAT_MAGIC: [u8; 32] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC2, 0xEA, 0x81, 0x60,
    0xB3, 0x14, 0x11, 0xCF, 0xBD, 0x92, 0x08, 0x00, 0x09, 0xC7, 0x31, 0x8C, 0x18, 0x1F, 0x10, 0x11,
];

fn sas_err(detail: impl Into<String>) -> IoError {
    IoError::CorruptedFile {
        format: "SAS7BDAT".into(),
        detail: detail.into(),
    }
}

fn read_sas_uint(buf: &[u8], ofs: usize, size: usize, is_le: bool) -> IoResult<u64> {
    if ofs + size > buf.len() {
        return Err(sas_err("unexpected end of sas7bdat buffer"));
    }
    let slice = &buf[ofs..ofs + size];
    Ok(match (size, is_le) {
        (2, true) => u64::from(LittleEndian::read_u16(slice)),
        (2, false) => u64::from(BigEndian::read_u16(slice)),
        (4, true) => u64::from(LittleEndian::read_u32(slice)),
        (4, false) => u64::from(BigEndian::read_u32(slice)),
        (8, true) => LittleEndian::read_u64(slice),
        (8, false) => BigEndian::read_u64(slice),
        _ => return Err(sas_err(format!("unsupported integer width {size}"))),
    })
}

fn read_sas_f64(slice: &[u8], width: usize, is_le: bool) -> Option<f64> {
    if width == 0 || width > 8 || slice.len() < width {
        return None;
    }
    let mut padded = [0u8; 8];
    if is_le {
        padded[8 - width..].copy_from_slice(&slice[..width]);
    } else {
        padded[..width].copy_from_slice(&slice[..width]);
    }
    let v = if is_le {
        LittleEndian::read_f64(&padded)
    } else {
        BigEndian::read_f64(&padded)
    };
    if v.is_nan() {
        None
    } else {
        Some(v)
    }
}

/// Decompresses SAS `SASYZCRL` (RLE) compressed row bytes into `row_len` bytes.
fn decompress_sas_rle(src: &[u8], expected_len: usize) -> IoResult<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0usize;
    while i < src.len() {
        let ctrl = src[i];
        i += 1;
        let cmd = ctrl & 0xF0;
        let lo = usize::from(ctrl & 0x0F);
        match cmd {
            0x00 | 0x10 => {
                // Copy `n` literal bytes.
                let n_extra = if i < src.len() {
                    let v = usize::from(src[i]);
                    i += 1;
                    v
                } else {
                    0
                };
                let n = if cmd == 0x00 {
                    lo * 256 + n_extra + 1
                } else {
                    lo * 256 + n_extra + 17
                };
                if i + n > src.len() {
                    return Err(sas_err("truncated RLE literal run"));
                }
                out.extend_from_slice(&src[i..i + n]);
                i += n;
            }
            0x40 => {
                let rep = if i < src.len() {
                    let v = usize::from(src[i]);
                    i += 1;
                    lo * 256 + v + 18
                } else {
                    return Err(sas_err("truncated RLE repeat run"));
                };
                if i >= src.len() {
                    return Err(sas_err("missing RLE repeat byte"));
                }
                let b = src[i];
                i += 1;
                out.resize(out.len() + rep, b);
            }
            0x50 => {
                let rep = if i < src.len() {
                    let v = usize::from(src[i]);
                    i += 1;
                    lo * 256 + v + 18
                } else {
                    return Err(sas_err("truncated RLE blank run"));
                };
                out.resize(out.len() + rep, b' ');
            }
            0x60 => {
                let n = lo + 17;
                out.resize(out.len() + n, b' ');
            }
            0x70 => {
                let n = lo + 17;
                out.resize(out.len() + n, 0);
            }
            0x80..=0xBF => {
                let n = usize::from(ctrl - 0x80) + 1;
                if i + n > src.len() {
                    return Err(sas_err("truncated short RLE literal"));
                }
                out.extend_from_slice(&src[i..i + n]);
                i += n;
            }
            0xC0 => {
                let n = lo + 3;
                if i >= src.len() {
                    return Err(sas_err("missing short RLE repeat byte"));
                }
                let b = src[i];
                i += 1;
                out.resize(out.len() + n, b);
            }
            0xD0 => {
                out.resize(out.len() + lo + 2, b'@');
            }
            0xE0 => {
                out.resize(out.len() + lo + 2, b' ');
            }
            0xF0 => {
                out.resize(out.len() + lo + 2, 0);
            }
            _ => return Err(sas_err(format!("invalid RLE opcode 0x{ctrl:02X}"))),
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct SasColumnMeta {
    offset: usize,
    width: usize,
    is_numeric: bool,
    name: String,
    label: Option<String>,
}

/// Reads a SAS `.sas7bdat` file into a [`Dataset`].
pub fn read_sas7bdat(path: impl AsRef<Path>, dataset_name: Option<&str>) -> IoResult<Dataset> {
    let path = path.as_ref();
    let mut raw = Vec::new();
    BufReader::new(File::open(path)?).read_to_end(&mut raw)?;

    if raw.len() < 1024 || raw[..32] != SAS7BDAT_MAGIC {
        return Err(sas_err("missing SAS7BDAT magic header"));
    }

    let u64_mode = raw[32] == b'3';
    let int_size = if u64_mode { 8usize } else { 4usize };
    let align1 = if raw[32] == b'3' { 4usize } else { 0usize };
    let align2 = if raw[35] == b'3' { 4usize } else { 0usize };
    let is_le = match raw[37] {
        1 => true,
        0 => false,
        other => return Err(sas_err(format!("invalid endianness marker {other}"))),
    };

    let header_size = read_sas_uint(&raw, 196 + align2, 4, is_le)? as usize;
    let page_size = read_sas_uint(&raw, 200 + align2, 4, is_le)? as usize;
    let page_count = read_sas_uint(&raw, 204 + align2, int_size, is_le)? as usize;
    let _ = align1;

    if header_size < 1024 || page_size < 64 || header_size > raw.len() {
        return Err(sas_err(format!(
            "invalid header_size ({header_size}) or page_size ({page_size})"
        )));
    }

    let page_hdr_size = if u64_mode { 40usize } else { 24usize };
    let page_type_ofs = if u64_mode { 32usize } else { 16usize };
    let ptr_size = if u64_mode { 24usize } else { 12usize };

    let mut row_length = 0usize;
    let mut row_count = 0usize;
    let mut mix_data_rows = 0usize;
    let mut col_texts: Vec<Vec<u8>> = Vec::new();
    let mut col_attrs: Vec<(usize, usize, bool)> = Vec::new();
    let mut col_names_refs: Vec<(usize, usize, usize)> = Vec::new();
    let mut col_label_refs: Vec<(usize, usize, usize)> = Vec::new();
    let mut compressed_rle = false;
    let mut data_pages: Vec<(usize, u16, usize)> = Vec::new(); // (page_start, page_type, subhdr_end)
    let mut rle_rows: Vec<Vec<u8>> = Vec::new();

    for p_idx in 0..page_count {
        let p_start = header_size + p_idx * page_size;
        if p_start + page_hdr_size > raw.len() {
            break;
        }
        let p_end = (p_start + page_size).min(raw.len());
        let page = &raw[p_start..p_end];

        let page_type = read_sas_uint(page, page_type_ofs, 2, is_le)? as u16;
        let _block_count = read_sas_uint(page, page_type_ofs + 2, 2, is_le)? as usize;
        let subhdr_count = read_sas_uint(page, page_type_ofs + 4, 2, is_le)? as usize;

        let subhdr_end = page_hdr_size + subhdr_count * ptr_size;
        if matches!(page_type, 0 | 0x0200 | 0x4000) {
            for s_idx in 0..subhdr_count {
                let ptr_ofs = page_hdr_size + s_idx * ptr_size;
                if ptr_ofs + ptr_size > page.len() {
                    break;
                }
                let s_ofs = read_sas_uint(page, ptr_ofs, int_size, is_le)? as usize;
                let s_len = read_sas_uint(page, ptr_ofs + int_size, int_size, is_le)? as usize;
                let s_comp = page[ptr_ofs + 2 * int_size];
                let s_type = page[ptr_ofs + 2 * int_size + 1];

                if s_len == 0 || s_ofs + s_len > page.len() {
                    continue;
                }
                let sh = &page[s_ofs..s_ofs + s_len];

                if s_comp == 4 && s_type == 1 {
                    rle_rows.push(sh.to_vec());
                    continue;
                }
                if s_comp != 0 || sh.len() < int_size {
                    continue;
                }

                // Identify subheader signature (32-bit signature sits in first 4 bytes in LE,
                // or at offset 0/4 in 64-bit).
                let sig32 = read_sas_uint(sh, 0, 4, is_le)? as u32;
                let sig64_hi = if u64_mode && sh.len() >= 8 {
                    read_sas_uint(sh, 4, 4, is_le)? as u32
                } else {
                    sig32
                };
                let sig = if sig32 == 0 && u64_mode {
                    sig64_hi
                } else {
                    sig32
                };

                match sig {
                    // ROW_SIZE
                    0xF7F7_F7F7 => {
                        let base = int_size;
                        if sh.len() >= base + 6 * int_size {
                            row_length =
                                read_sas_uint(sh, base + 5 * int_size, int_size, is_le)? as usize;
                            row_count =
                                read_sas_uint(sh, base + 6 * int_size, int_size, is_le)? as usize;
                        }
                        if sh.len() >= base + 16 * int_size {
                            mix_data_rows =
                                read_sas_uint(sh, base + 15 * int_size, int_size, is_le)? as usize;
                        }
                    }
                    // COL_SIZE
                    0xF6F6_F6F6 => {}
                    // COL_TEXT
                    0xFFFF_FFFD => {
                        col_texts.push(sh.to_vec());
                        if sh.windows(8).any(|w| w == b"SASYZCRL") {
                            compressed_rle = true;
                        } else if sh.windows(8).any(|w| w == b"SASYZCR2") {
                            return Err(IoError::UnsupportedFormat(
                                "SAS RDC compression (SASYZCR2) is not supported".into(),
                            ));
                        }
                    }
                    // COL_ATTR
                    0xFFFF_FFFC => {
                        let entry_sz = int_size + 8;
                        let mut p = int_size * 2;
                        while p + entry_sz <= sh.len() {
                            let c_ofs = read_sas_uint(sh, p, int_size, is_le)? as usize;
                            let c_width = read_sas_uint(sh, p + int_size, 4, is_le)? as usize;
                            let c_type = sh[p + int_size + 6];
                            if c_width > 0 {
                                col_attrs.push((c_ofs, c_width, c_type == 1));
                            }
                            p += entry_sz;
                        }
                    }
                    // COL_NAME
                    0xFFFF_FFFF => {
                        let mut p = int_size * 2;
                        while p + 8 <= sh.len() {
                            let txt_idx = read_sas_uint(sh, p, 2, is_le)? as usize;
                            let txt_ofs = read_sas_uint(sh, p + 2, 2, is_le)? as usize;
                            let txt_len = read_sas_uint(sh, p + 4, 2, is_le)? as usize;
                            col_names_refs.push((txt_idx, txt_ofs, txt_len));
                            p += 8;
                        }
                    }
                    // COL_LABEL / FORMAT
                    0xFFFF_FFFB => {
                        // Contains format (bytes 34..40 in 64-bit or 22..28 in 32-bit) and label refs.
                        let lbl_ofs = if u64_mode { 46 } else { 34 };
                        if sh.len() >= lbl_ofs + 6 {
                            let txt_idx = read_sas_uint(sh, lbl_ofs, 2, is_le)? as usize;
                            let txt_ofs = read_sas_uint(sh, lbl_ofs + 2, 2, is_le)? as usize;
                            let txt_len = read_sas_uint(sh, lbl_ofs + 4, 2, is_le)? as usize;
                            col_label_refs.push((txt_idx, txt_ofs, txt_len));
                        }
                    }
                    _ => {}
                }
            }
        }

        if matches!(page_type, 0x0100 | 0x0200 | 0x4000) {
            let aligned_sub_end = subhdr_end.div_ceil(8) * 8;
            data_pages.push((p_start, page_type, aligned_sub_end));
        }
    }

    if col_attrs.is_empty() || row_length == 0 {
        return Err(sas_err("no column metadata found in SAS7BDAT file"));
    }

    let lookup_text = |idx: usize, ofs: usize, len: usize| -> Option<String> {
        let block = col_texts.get(idx)?;
        let start = int_size + ofs;
        if len == 0 || start + len > block.len() {
            return None;
        }
        let s = String::from_utf8_lossy(&block[start..start + len])
            .trim_end_matches(['\0', ' '])
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };

    let mut sas_cols = Vec::with_capacity(col_attrs.len());
    for (ci, &(offset, width, is_numeric)) in col_attrs.iter().enumerate() {
        let name = col_names_refs
            .get(ci)
            .and_then(|&(i, o, l)| lookup_text(i, o, l))
            .unwrap_or_else(|| format!("COL_{}", ci + 1));
        let label = col_label_refs
            .get(ci)
            .and_then(|&(i, o, l)| lookup_text(i, o, l));
        sas_cols.push(SasColumnMeta {
            offset,
            width,
            is_numeric,
            name,
            label,
        });
    }

    let mut raw_rows: Vec<Vec<u8>> = Vec::with_capacity(row_count);
    if compressed_rle {
        for rle in rle_rows {
            if raw_rows.len() >= row_count && row_count > 0 {
                break;
            }
            raw_rows.push(decompress_sas_rle(&rle, row_length)?);
        }
    } else {
        for (p_start, page_type, subhdr_end) in data_pages {
            let p_end = (p_start + page_size).min(raw.len());
            let page = &raw[p_start..p_end];
            let data_start = if page_type == 0x0200 {
                subhdr_end
            } else {
                page_hdr_size
            };
            let max_in_page = if page_type == 0x0200 && mix_data_rows > 0 {
                mix_data_rows
            } else {
                usize::MAX
            };
            let mut pos = data_start;
            let mut taken = 0usize;
            while pos + row_length <= page.len()
                && taken < max_in_page
                && (row_count == 0 || raw_rows.len() < row_count)
            {
                raw_rows.push(page[pos..pos + row_length].to_vec());
                pos += row_length;
                taken += 1;
            }
        }
    }

    let raw_headers: Vec<String> = sas_cols.iter().map(|c| c.name.clone()).collect();
    let sanitized = sanitize_column_names(&raw_headers);

    let mut df_cols = Vec::with_capacity(sas_cols.len());
    let mut variables = IndexMap::with_capacity(sas_cols.len());

    for (col_meta, san) in sas_cols.iter().zip(sanitized.iter()) {
        if col_meta.is_numeric {
            let vals: Vec<Option<f64>> = raw_rows
                .iter()
                .map(|row| {
                    if col_meta.offset + col_meta.width <= row.len() {
                        read_sas_f64(
                            &row[col_meta.offset..col_meta.offset + col_meta.width],
                            col_meta.width,
                            is_le,
                        )
                    } else {
                        None
                    }
                })
                .collect();
            df_cols.push(Column::from(Series::new(
                PlSmallStr::from(san.name.as_str()),
                vals,
            )));
            let mut meta = VariableMetadata::new_numeric(&san.name)?;
            meta.label = col_meta
                .label
                .clone()
                .or_else(|| san.original_label.clone());
            variables.insert(san.name.clone(), meta);
        } else {
            let vals: Vec<String> = raw_rows
                .iter()
                .map(|row| {
                    if col_meta.offset + col_meta.width <= row.len() {
                        String::from_utf8_lossy(
                            &row[col_meta.offset..col_meta.offset + col_meta.width],
                        )
                        .trim_end_matches([' ', '\0'])
                        .to_string()
                    } else {
                        String::new()
                    }
                })
                .collect();
            df_cols.push(Column::from(Series::new(
                PlSmallStr::from(san.name.as_str()),
                vals,
            )));
            let mut meta = VariableMetadata::new_string(&san.name, col_meta.width.max(1))?;
            meta.label = col_meta
                .label
                .clone()
                .or_else(|| san.original_label.clone());
            variables.insert(san.name.clone(), meta);
        }
    }

    let df = DataFrame::new(raw_rows.len(), df_cols)?;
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
        weight_variable: None,
        filter_variable: None,
        split_file: SplitFileConfig::Off,
        custom_attributes: IndexMap::new(),
    })
    .map_err(IoError::from)
}
