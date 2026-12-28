//! Tabele CSV i XLSX (M4.5, ADR 0020 §3).

use std::io::{Cursor, Write};

use bc_io::table::{read, TableData, TableOptions};

fn csv(data: &[u8]) -> TableData {
    read(data, &TableOptions::default()).unwrap()
}

#[test]
fn req_05_028_csv_delimiters_and_quotes() {
    for text in [
        "Imię;Miasto\nAla;Łódź\nJan;\"Bielsko; Biała\"\n",
        "Imię,Miasto\r\nAla,Łódź\r\nJan,\"Bielsko; Biała\"\r\n",
        "Imię\tMiasto\nAla\tŁódź\nJan\tBielsko; Biała",
        "sep=|\nImię|Miasto\nAla|Łódź\nJan|Bielsko; Biała",
    ] {
        let t = csv(text.as_bytes());
        assert_eq!(t.columns, ["Imię", "Miasto"], "{text}");
        assert_eq!(
            t.rows,
            [["Ala", "Łódź"], ["Jan", "Bielsko; Biała"]],
            "{text}"
        );
    }
    // przecinek dziesiętny nie jest separatorem
    let t = csv("Nazwa;Cena\nA;1,50\nB;2,75\n".as_bytes());
    assert_eq!(t.rows[1], ["B", "2,75"]);
    // jedna kolumna
    assert_eq!(csv(b"Kod\n1\n2\n").columns, ["Kod"]);
    // cudzysłów w cudzysłowie i nowy wiersz w komórce
    let t = csv(b"A;B\n\"a \"\"b\"\"\";\"x\ny\"\n");
    assert_eq!(t.rows, [["a \"b\"", "x\ny"]]);
}

#[test]
fn req_05_028_csv_encodings() {
    let text = "Imię;Miasto\nŻaneta;Łódź\n";
    let want = csv(text.as_bytes());
    assert_eq!(want.rows, [["Żaneta", "Łódź"]]);
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend(text.as_bytes());
    assert_eq!(csv(&bom), want);
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(csv(&utf16), want);
    // tak zapisuje polski Excel
    let (cp1250, _, bad) = encoding_rs::WINDOWS_1250.encode(text);
    assert!(!bad);
    assert_eq!(csv(&cp1250), want);
}

#[test]
fn req_05_028_csv_uneven_rows_and_names() {
    let t = csv(b"A;A;;{x}\n1\n\n;;;\n1;2;3;4;5\n");
    assert_eq!(t.columns, ["A", "A 2", "Kolumna 3", "x", "Kolumna 5"]);
    // puste wiersze pominięte, krótkie dopełnione
    assert_eq!(t.rows, [["1", "", "", "", ""], ["1", "2", "3", "4", "5"]]);
    let o = TableOptions {
        header: false,
        delimiter: Some(','),
        ..TableOptions::default()
    };
    let t = read(b"a;b,c\n", &o).unwrap();
    assert_eq!(t.columns, ["Kolumna 1", "Kolumna 2"]);
    assert_eq!(t.rows, [["a;b", "c"]]);
    for bad in [&b""[..], b"\n\n", b"\x00\x01\x02\x03"] {
        assert!(read(bad, &TableOptions::default()).is_err());
    }
    // stary XLS: zrozumiała odmowa
    let e = read(b"\xD0\xCF\x11\xE0\xA1\xB1", &TableOptions::default()).unwrap_err();
    assert!(e.to_string().contains("XLSX"), "{e}");
}

/// Najmniejszy skoroszyt: dwa arkusze, wspólne napisy, liczby, data i formuła.
fn workbook() -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let pkg = "http://schemas.openxmlformats.org/package/2006";
    let sheet = |rows: &str| {
        format!("<worksheet xmlns=\"{main}\"><sheetData>{rows}</sheetData></worksheet>")
    };
    for (name, body) in [
        (
            "[Content_Types].xml",
            format!(
                "<Types xmlns=\"{pkg}/content-types\"><Default Extension=\"xml\" \
                 ContentType=\"application/xml\"/></Types>"
            ),
        ),
        (
            "_rels/.rels",
            format!(
                "<Relationships xmlns=\"{pkg}/relationships\"><Relationship Id=\"r1\" \
                 Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
            ),
        ),
        (
            "xl/workbook.xml",
            format!(
                "<workbook xmlns=\"{main}\" xmlns:r=\"{rel}\"><sheets>\
                 <sheet name=\"Lista\" sheetId=\"1\" r:id=\"r1\"/>\
                 <sheet name=\"Inne\" sheetId=\"2\" r:id=\"r2\"/></sheets></workbook>"
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                "<Relationships xmlns=\"{pkg}/relationships\">\
                 <Relationship Id=\"r1\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
                 <Relationship Id=\"r2\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet2.xml\"/>\
                 <Relationship Id=\"r3\" Type=\"{rel}/sharedStrings\" Target=\"sharedStrings.xml\"/>\
                 <Relationship Id=\"r4\" Type=\"{rel}/styles\" Target=\"styles.xml\"/>\
                 </Relationships>"
            ),
        ),
        (
            "xl/styles.xml",
            format!(
                "<styleSheet xmlns=\"{main}\"><cellXfs count=\"3\"><xf numFmtId=\"0\"/>\
                 <xf numFmtId=\"14\"/><xf numFmtId=\"22\"/></cellXfs></styleSheet>"
            ),
        ),
        (
            "xl/sharedStrings.xml",
            format!(
                "<sst xmlns=\"{main}\" count=\"4\" uniqueCount=\"4\"><si><t>Nazwa</t></si>\
                 <si><t>Sztuk</t></si><si><t>Data</t></si><si><t>Śruba</t></si></sst>"
            ),
        ),
        (
            "xl/worksheets/sheet1.xml",
            sheet(
                "<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c>\
                 <c r=\"C1\" t=\"s\"><v>2</v></c></row>\
                 <row r=\"3\"><c r=\"A3\" t=\"s\"><v>3</v></c><c r=\"B3\"><v>120</v></c>\
                 <c r=\"C3\" s=\"1\"><v>46023</v></c></row>\
                 <row r=\"4\"><c r=\"A4\" t=\"str\"><f>\"M\"&amp;8</f><v>M8</v></c>\
                 <c r=\"B4\"><v>2.5</v></c><c r=\"C4\" s=\"2\"><v>46023.5</v></c></row>",
            ),
        ),
        (
            "xl/worksheets/sheet2.xml",
            sheet("<row r=\"1\"><c r=\"A1\"><v>7</v></c></row>"),
        ),
    ] {
        z.start_file(name, o).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}

#[test]
fn req_05_029_xlsx_sheets_numbers_and_dates() {
    let data = workbook();
    let t = csv(&data);
    assert_eq!(t.sheets, ["Lista", "Inne"]);
    assert_eq!(t.sheet.as_deref(), Some("Lista"));
    assert_eq!(t.columns, ["Nazwa", "Sztuk", "Data"]);
    // pusty wiersz 2 pominięty; liczby całkowite bez „.0”
    assert_eq!(
        t.rows,
        [
            ["Śruba", "120", "2026-01-01"],
            ["M8", "2.5", "2026-01-01 12:00:00"]
        ]
    );
    let o = |sheet| TableOptions {
        header: false,
        sheet: Some(sheet),
        ..TableOptions::default()
    };
    assert_eq!(read(&data, &o("Inne")).unwrap().rows, [["7"]]);
    let e = read(&data, &o("Trzeci")).unwrap_err().to_string();
    assert!(e.contains("Lista"), "{e}");
    // uszkodzony plik nie przerywa programu
    for n in [10, 200, data.len() / 2, data.len() - 30] {
        let _ = read(&data[..n], &TableOptions::default());
    }
}
