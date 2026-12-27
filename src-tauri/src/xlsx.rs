//! 固定工作表名称，字符串以原文保存在单元格中，不生成公式或外部链接。
use std::io::{Seek, Write};
use zip::{write::SimpleFileOptions, ZipWriter};
#[derive(serde::Deserialize)]
pub struct Sheet {
    columns: Vec<String>,
    types: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}
fn column(mut n: usize) -> String {
    let mut name = String::new();
    while n > 0 {
        n -= 1;
        name.insert(0, (65 + n % 26) as u8 as char);
        n /= 26
    }
    name
}
fn date(v: &str) -> Option<(usize, f64)> {
    if !v.is_ascii() || !matches!(v.len(), 10 | 19) || &v[4..5] != "-" || &v[7..8] != "-" {
        return None;
    }
    let num = |a: &str| a.parse::<i32>().ok();
    let (y, m, d) = (num(&v[..4])?, num(&v[5..7])?, num(&v[8..10])?);
    if !(1901..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [
        31,
        28 + i32::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=months[m as usize - 1]).contains(&d) {
        return None;
    }
    let days = |n: i32| 365 * n + n / 4 - n / 100 + n / 400;
    let serial =
        (days(y - 1) - days(1899) + 1 + months[..m as usize - 1].iter().sum::<i32>() + d) as f64;
    if v.len() == 10 {
        return Some((1, serial));
    }
    if !matches!(&v[10..11], " " | "T") || &v[13..14] != ":" || &v[16..17] != ":" {
        return None;
    }
    let (h, m, s) = (num(&v[11..13])?, num(&v[14..16])?, num(&v[17..])?);
    if !(0..24).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&s) {
        return None;
    }
    Some((2, serial + f64::from(h * 3600 + m * 60 + s) / 86400.))
}
fn cell(v: &str, ty: &str) -> String {
    if ty == "number"
        && v.bytes().filter(u8::is_ascii_digit).count() <= 15
        && !v
            .trim_start_matches('-')
            .as_bytes()
            .windows(2)
            .next()
            .is_some_and(|x| x[0] == b'0' && x[1].is_ascii_digit())
        && v.parse::<f64>().is_ok_and(f64::is_finite)
    {
        return format!("><v>{v}</v></c>");
    }
    if ty == "date" {
        if let Some((s, n)) = date(v) {
            return format!(" s=\"{s}\"><v>{n}</v></c>");
        }
    }
    // Excel 仅将 _xHHHH_ 识别为转义。普通下划线必须原样保留，以便导入时匹配列名。
    let mut literal = String::with_capacity(v.len());
    for (i, c) in v.char_indices() {
        if c == '_'
            && v.as_bytes().get(i..i + 7).is_some_and(|s| {
                s[1] == b'x' && s[6] == b'_' && s[2..6].iter().all(u8::is_ascii_hexdigit)
            })
        {
            literal.push_str("_x005F_");
        } else {
            literal.push(c)
        }
    }
    let t = literal
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;");
    format!(" t=\"inlineStr\"><is><t xml:space=\"preserve\">{t}</t></is></c>")
}

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;
fn row(z: &mut impl Write, line: usize, row: &[Option<String>], types: &[String]) -> Fallible<()> {
    write!(z, "<row r=\"{line}\">")?;
    for (j, v) in row.iter().enumerate() {
        if let Some(v) = v {
            if v.encode_utf16().count() > 32767
                || v.chars().any(|c| {
                    matches!(c, '\u{fffe}' | '\u{ffff}')
                        || (c < ' ' && !matches!(c, '\r' | '\n' | '\t'))
                })
            {
                return Err("invalid cell".into());
            }
            write!(
                z,
                "<c r=\"{}{line}\"{}",
                column(j + 1),
                cell(v, if line == 1 { "" } else { &types[j] })
            )?;
        }
    }
    write!(z, "</row>")?;

    Ok(())
}
fn start<W: Write + Seek>(z: &mut ZipWriter<W>, n: usize, columns: &[String]) -> Fallible<()> {
    if n > 100 {
        return Err("too many sheets".into());
    }
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let opts = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    z.start_file(format!("xl/worksheets/sheet{n}.xml"), opts)?;
    write!(
        z,
        r#"<worksheet xmlns="{main}"><sheetFormatPr defaultColWidth="22" defaultRowHeight="15"/><sheetData>"#
    )?;

    row(
        z,
        1,
        &columns.iter().cloned().map(Some).collect::<Vec<_>>(),
        &[],
    )
}
fn finish<W: Write + Seek>(mut z: ZipWriter<W>, count: usize) -> Fallible<W> {
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
    let mime = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    z.start_file("_rels/.rels", opts)?;
    write!(
        z,
        r#"<Relationships xmlns="{pkg}"><Relationship Id="book" Type="{rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    )?;
    let mut types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{mime}.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="{mime}.styles+xml"/>"#
    );
    let mut book = format!(r#"<workbook xmlns="{main}" xmlns:r="{rel}"><sheets>"#);
    let mut links = format!(
        r#"<Relationships xmlns="{pkg}"><Relationship Id="style" Type="{rel}/styles" Target="styles.xml"/>"#
    );
    z.start_file("xl/styles.xml", opts)?;
    write!(
        z,
        r#"<styleSheet xmlns="{main}"><numFmts count="2"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/><numFmt numFmtId="165" formatCode="yyyy-mm-dd hh:mm:ss"/></numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0"/></cellStyleXfs><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="164" applyNumberFormat="1"/><xf numFmtId="165" applyNumberFormat="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
    )?;
    for n in 1..=count {
        book += &format!(r#"<sheet name="结果 {n}" sheetId="{n}" r:id="s{n}"/>"#);
        links += &format!(
            r#"<Relationship Id="s{n}" Type="{rel}/worksheet" Target="worksheets/sheet{n}.xml"/>"#
        );
        types += &format!(
            r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="{mime}.worksheet+xml"/>"#
        );
    }
    for (name, body) in [
        ("[Content_Types].xml", types + "</Types>"),
        ("xl/workbook.xml", book + "</sheets></workbook>"),
        ("xl/_rels/workbook.xml.rels", links + "</Relationships>"),
    ] {
        z.start_file(name, opts)?;
        z.write_all(body.as_bytes())?;
    }
    Ok(z.finish()?)
}
fn workbook<W: Write + Seek>(out: W, sheets: &[Sheet]) -> Result<(), Box<dyn std::error::Error>> {
    let mut z = ZipWriter::new(out);

    for (i, sheet) in sheets.iter().enumerate() {
        start(&mut z, i + 1, &sheet.columns)?;
        for (k, values) in sheet.rows.iter().enumerate() {
            row(&mut z, k + 2, values, &sheet.types)?;
        }
        write!(z, "</sheetData></worksheet>")?;
    }
    finish(z, sheets.len())?;
    Ok(())
}

use std::{collections::HashMap, sync::Mutex, time::Instant};
use uuid::Uuid;
type FileZip = ZipWriter<tempfile::NamedTempFile>;
struct Stream {
    zip: FileZip,
    path: std::path::PathBuf,
    columns: Vec<String>,
    types: Vec<String>,
    sheets: usize,
    lines: usize,
    used: Instant,
}
impl Stream {
    fn append(&mut self, rows: Vec<Vec<Option<String>>>, limit: usize) -> Fallible<()> {
        if rows.len() > 500 {
            return Err("batch".into());
        }
        for values in rows {
            if self.lines == limit {
                write!(self.zip, "</sheetData></worksheet>")?;
                self.sheets += 1;
                start(&mut self.zip, self.sheets, &self.columns)?;
                self.lines = 0
            }
            if values.len() != self.columns.len() {
                return Err("columns".into());
            }
            self.lines += 1;
            row(&mut self.zip, self.lines + 1, &values, &self.types)?;
        }
        self.used = Instant::now();
        Ok(())
    }
    fn save(mut self) -> Fallible<()> {
        write!(self.zip, "</sheetData></worksheet>")?;
        let file = finish(self.zip, self.sheets)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(self.path)?;
        Ok(())
    }
}
#[derive(Default)]
pub struct Streams(Mutex<HashMap<Uuid, Stream>>);
impl Streams {
    pub fn expire(&self) {
        self.0
            .lock()
            .unwrap()
            .retain(|_, s| s.used.elapsed().as_secs() < 300);
    }
}
#[tauri::command]
pub async fn xlsx_stream(
    streams: tauri::State<'_, Streams>,
    action: String,
    id: String,
    sheet: Option<Sheet>,
) -> Result<String, String> {
    let problem = "Excel 写入失败，请检查剩余空间、字段长度和文件名";
    if action == "begin" {
        let Sheet { columns, types, .. } = sheet.ok_or(problem)?;
        if columns.is_empty() || columns.len() > 16384 || columns.len() != types.len() {
            return Err(problem.into());
        }
        let Some(dest) = rfd::AsyncFileDialog::new()
            .add_filter("Excel", &["xlsx"])
            .set_file_name("opshub.xlsx")
            .save_file()
            .await
        else {
            return Ok(String::new());
        };
        let path = dest.path().to_owned();
        if path.exists()
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
        {
            return Err("请选择未占用的 .xlsx 文件名".into());
        }
        let mut all = streams.0.lock().unwrap();
        if all.len() >= 4 {
            return Err("已有四个导出任务".into());
        }
        let mut zip = ZipWriter::new(
            tempfile::NamedTempFile::new_in(path.parent().ok_or(problem)?).map_err(|_| problem)?,
        );
        start(&mut zip, 1, &columns).map_err(|_| problem)?;
        let key = Uuid::new_v4();
        all.insert(
            key,
            Stream {
                zip,
                path,
                columns,
                types,
                sheets: 1,
                lines: 0,
                used: Instant::now(),
            },
        );
        return Ok(key.to_string());
    }
    let key = Uuid::parse_str(&id).map_err(|_| problem)?;
    let mut s = streams
        .0
        .lock()
        .unwrap()
        .remove(&key)
        .ok_or("导出已取消或过期")?;
    match action.as_str() {
        "append" => {
            let page = sheet.ok_or(problem)?;
            let completed =
                tokio::task::spawn_blocking(move || s.append(page.rows, 100_000).ok().map(|_| s))
                    .await
                    .map_err(|_| problem)?
                    .ok_or(problem)?;
            streams.0.lock().unwrap().insert(key, completed);
        }
        "finish" => {
            tokio::task::spawn_blocking(move || s.save().is_ok())
                .await
                .map_err(|_| problem)?
                .then_some(())
                .ok_or(problem)?;
        }
        "cancel" => {}
        _ => return Err(problem.into()),
    }
    Ok(id)
}
#[tauri::command]
pub async fn export_xlsx(sheets: Vec<Sheet>) -> Result<bool, String> {
    if sheets.is_empty()
        || sheets.len() > 100
        || sheets.iter().any(|s| {
            s.columns.is_empty()
                || s.columns.len() > 16384
                || s.columns.len() != s.types.len()
                || s.rows.len() >= 1048576
                || s.rows.iter().any(|r| r.len() != s.columns.len())
        })
        || sheets
            .iter()
            .map(|s| s.columns.len() * (s.rows.len() + 1))
            .sum::<usize>()
            > 2000000
    {
        return Err("请减少工作表或导出范围，最多 200 万个单元格".into());
    }
    let Some(f) = rfd::AsyncFileDialog::new()
        .add_filter("Excel", &["xlsx"])
        .set_file_name("opshub.xlsx")
        .save_file()
        .await
    else {
        return Ok(false);
    };
    let path = f.path().to_owned();
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
        || path.exists()
    {
        return Err("请选择未占用的 .xlsx 文件名".into());
    }
    tokio::task::spawn_blocking(move || {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or("目标路径无效")?)
            .map_err(|_| "无法创建临时文件")?;
        workbook(file.as_file_mut(), &sheets)
            .map_err(|_| "写入失败，请检查磁盘、非法字符或超过 32767 字的单元格")?;
        file.persist_noclobber(path)
            .map_err(|_| "保存失败，请选择新文件名")?;
        Ok(true)
    })
    .await
    .map_err(|_| "导出失败")?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xlsx_pages_split_and_clean_up() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.xlsx");
        let stream = || {
            let mut zip = ZipWriter::new(tempfile::NamedTempFile::new_in(dir.path()).unwrap());
            let columns = vec!["id".into()];
            start(&mut zip, 1, &columns).unwrap();
            Stream {
                zip,
                path: path.clone(),
                columns,
                types: vec!["text".into()],
                lines: 0,
                sheets: 1,
                used: Instant::now(),
            }
        };
        drop(stream());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let mut s = stream();
        for i in 1..=5 {
            s.append(vec![vec![Some(format!("sample_{i}"))]], 2)
                .unwrap()
        }
        s.save().unwrap();
        assert!(stream().save().is_err());
        let mut book = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        for n in 1..=3 {
            let mut data = String::new();
            book.by_name(&format!("xl/worksheets/sheet{n}.xml"))
                .unwrap()
                .read_to_string(&mut data)
                .unwrap();
            assert!(data.contains(&format!("sample_{}", 2 * n - 1)) && data.contains(">id<"));
        }
    }
    #[test]
    fn typed_sheets_preserve_precision_and_block_formulas() {
        use std::io::{Cursor, Read};
        assert_eq!(column(27), "AA");
        assert!(cell("item_name", "text").contains(">item_name<"));
        assert_eq!(date("2024-01-01"), Some((1, 45292.)));
        assert_eq!(date("2024-02-30"), None);
        assert_eq!(date("2024-01-01 12:00:00"), Some((2, 45292.5)));
        let sample = || Sheet {
            columns: vec![
                "item_name".into(),
                "id".into(),
                "date".into(),
                "price".into(),
            ],
            types: vec![
                "text".into(),
                "number".into(),
                "date".into(),
                "number".into(),
            ],
            rows: vec![vec![
                Some("=1+2<&".into()),
                Some("1234567890123456789".into()),
                Some("2024-01-01".into()),
                Some("1.25".into()),
            ]],
        };
        let mut file = Cursor::new(Vec::new());
        workbook(&mut file, &[sample(), sample()]).unwrap();
        let mut z = zip::ZipArchive::new(&mut file).unwrap();
        let mut xml = String::new();
        z.by_name("xl/worksheets/sheet2.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("=1+2&lt;&amp;") && !xml.contains("<f>"));
        assert!(
            xml.contains("1234567890123456789</t>")
                && xml.contains("<v>45292</v>")
                && xml.contains("<v>1.25</v>")
        );
        if let Ok(path) = std::env::var("OPSHUB_TEST_XLSX") {
            std::fs::File::create_new(path)
                .unwrap()
                .write_all(file.get_ref())
                .unwrap();
        }
    }
}
