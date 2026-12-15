//! Leitura do JUnit XML do comando de nota: resultado por teste, id `classname::name`.
use std::collections::BTreeMap;
use std::path::Path;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

/// Id do teste → passou. Ordenado para a saída e as listas gravadas saírem estáveis.
pub type Results = BTreeMap<String, bool>;

/// Lê o arquivo gravado pelo comando de nota.
///
/// # Errors
///
/// Arquivo ausente, fora de UTF-8 ou que não é JUnit; o texto é o motivo, para o `grade_error`.
pub fn read(file: &Path) -> Result<Results, String> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("o comando de nota não gravou o arquivo".to_owned());
        }
        Err(error) => return Err(format!("não deu para ler: {error}")),
    };
    let text = String::from_utf8(bytes).map_err(|_| "não está em UTF-8".to_owned())?;
    parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

/// Cada `<testcase>`, em qualquer nível de `<testsuite>`. Passou = sem `<failure>`, `<error>` nem
/// `<skipped>` dentro: pulado não cumpre o teste. O mesmo id duas vezes só passa se passou nas duas.
///
/// # Errors
///
/// XML malformado, raiz que não é `testsuites`/`testsuite` ou `testcase` sem `name`.
pub fn parse(xml: &str) -> Result<Results, String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut results = Results::new();
    let mut root_seen = false;
    let mut current: Option<(String, bool)> = None;
    loop {
        let event = reader.read_event().map_err(|error| format!("XML inválido: {error}"))?;
        let (start, closes) = match &event {
            Event::Start(start) => (start, false),
            Event::Empty(start) => (start, true),
            Event::End(end) => {
                if end.local_name().as_ref() == "testcase"
                    && let Some((id, passed)) = current.take()
                {
                    record(&mut results, id, passed);
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let name = start.local_name();
        let name = name.as_ref();
        if !root_seen {
            if !matches!(name, "testsuites" | "testsuite") {
                return Err(format!("raiz <{name}>, esperado <testsuites> ou <testsuite>"));
            }
            root_seen = true;
        }
        match name {
            "testcase" => {
                let id = test_id(start)?;
                if closes { record(&mut results, id, true) } else { current = Some((id, true)) }
            }
            "failure" | "error" | "skipped" => {
                if let Some((_, passed)) = &mut current {
                    *passed = false;
                }
            }
            _ => {}
        }
    }
    if !root_seen {
        return Err("arquivo vazio, sem <testsuites>".to_owned());
    }
    Ok(results)
}

fn record(results: &mut Results, id: String, passed: bool) {
    results.entry(id).and_modify(|seen| *seen &= passed).or_insert(passed);
}

/// `classname::name`; sem `classname` (ou vazio), só o `name`.
fn test_id(start: &BytesStart<'_>) -> Result<String, String> {
    let attribute = |key: &str| -> Result<Option<String>, String> {
        let found = start.try_get_attribute(key).map_err(|error| format!("atributo inválido em <testcase>: {error}"))?;
        found
            .map(|value| value.normalized_value(XmlVersion::Implicit1_0).map(std::borrow::Cow::into_owned))
            .transpose()
            .map_err(|error| format!("atributo {key} inválido em <testcase>: {error}"))
    };
    let name = attribute("name")?.ok_or_else(|| "<testcase> sem name".to_owned())?;
    Ok(match attribute("classname")?.filter(|classname| !classname.is_empty()) {
        Some(classname) => format!("{classname}::{name}"),
        None => name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pytest_report_gives_one_result_per_test() {
        let xml = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
            "<testsuites><testsuite name=\"pytest\" tests=\"5\">",
            "<testcase classname=\"tests.api.test_x.TestY\" name=\"test_z[a&amp;b]\" time=\"0.1\" />",
            "<testcase classname=\"tests.api.test_x\" name=\"test_fail\"><failure message=\"assert\">trace</failure></testcase>",
            "<testcase classname=\"tests.api.test_x\" name=\"test_error\"><error message=\"boom\"/></testcase>",
            "<testcase classname=\"tests.api.test_x\" name=\"test_skip\"><skipped message=\"x\"/></testcase>",
            "<testcase classname=\"tests.api.test_x\" name=\"test_out\"><system-out>ok</system-out></testcase>",
            "</testsuite></testsuites>",
        );
        let results = parse(xml).unwrap();
        let expected: Results = [
            ("tests.api.test_x.TestY::test_z[a&b]", true),
            ("tests.api.test_x::test_fail", false),
            ("tests.api.test_x::test_error", false),
            ("tests.api.test_x::test_skip", false),
            ("tests.api.test_x::test_out", true),
        ]
        .into_iter()
        .map(|(id, passed)| (id.to_owned(), passed))
        .collect();
        assert_eq!(results, expected);
    }

    #[test]
    fn collection_error_without_classname_keeps_the_name() {
        let xml = "<testsuite><testcase classname=\"\" name=\"tests.test_x\"><error message=\"collection failure\"/></testcase></testsuite>";
        assert_eq!(parse(xml).unwrap().get("tests.test_x"), Some(&false));
    }

    #[test]
    fn same_id_twice_passes_only_if_both_passed() {
        let xml = concat!(
            "<testsuites><testsuite><testcase classname=\"a\" name=\"t\"/></testsuite>",
            "<testsuite><testcase classname=\"a\" name=\"t\"><failure/></testcase></testsuite></testsuites>",
        );
        assert_eq!(parse(xml).unwrap().get("a::t"), Some(&false));
    }

    #[test]
    fn rerun_marks_do_not_fail_the_test() {
        let xml = "<testsuite><testcase classname=\"a\" name=\"t\"><flakyFailure message=\"1ª\"/></testcase></testsuite>";
        assert_eq!(parse(xml).unwrap().get("a::t"), Some(&true));
    }

    #[test]
    fn what_is_not_junit_is_refused() {
        assert!(parse("<html><body/></html>").unwrap_err().contains("<html>"));
        assert!(parse("").unwrap_err().contains("vazio"));
        assert!(parse("<testsuite><testcase classname=\"a\"/></testsuite>").unwrap_err().contains("sem name"));
        assert!(parse("<testsuite><testcase name=\"a\"></testsuite>").unwrap_err().contains("XML inválido"));
    }

    #[test]
    fn missing_file_says_the_grade_command_did_not_write_it() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(read(&root.path().join("junit.xml")).unwrap_err(), "o comando de nota não gravou o arquivo");
    }
}
