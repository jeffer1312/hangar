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
            if name == "TestRun" {
                return parse_trx(xml);
            }
            if !matches!(name, "testsuites" | "testsuite") {
                return Err(format!("raiz <{name}>, esperado <testsuites>, <testsuite> ou <TestRun> (TRX)"));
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

/// TRX do `dotnet test`: id `className::nome`, com o nome sem o `className.` que o xUnit põe na frente.
/// Resultado com `InnerResults` (linhas de dados do MSTest) conta pelas filhas; só `Passed` passa.
fn parse_trx(xml: &str) -> Result<Results, String> {
    struct Outcome {
        test_id: String,
        name: String,
        passed: bool,
        parent: bool,
    }
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut outcomes: Vec<Outcome> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut classes: BTreeMap<String, String> = BTreeMap::new();
    let mut unit_test: Option<String> = None;
    loop {
        let event = reader.read_event().map_err(|error| format!("XML inválido: {error}"))?;
        match &event {
            Event::Start(start) | Event::Empty(start) => {
                let name = start.local_name();
                match name.as_ref() {
                    "UnitTestResult" => {
                        outcomes.push(Outcome {
                            test_id: attribute(start, "testId")?.unwrap_or_default(),
                            name: attribute(start, "testName")?.ok_or_else(|| "<UnitTestResult> sem testName".to_owned())?,
                            passed: attribute(start, "outcome")?.as_deref() == Some("Passed"),
                            parent: false,
                        });
                        if matches!(event, Event::Start(_)) {
                            open.push(outcomes.len() - 1);
                        }
                    }
                    "InnerResults" => {
                        if let Some(&at) = open.last() {
                            outcomes[at].parent = true;
                        }
                    }
                    "UnitTest" => unit_test = attribute(start, "id")?,
                    "TestMethod" => {
                        if let (Some(id), Some(class)) = (&unit_test, attribute(start, "className")?) {
                            classes.insert(id.clone(), class);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(end) => match end.local_name().as_ref() {
                "UnitTestResult" => {
                    open.pop();
                }
                "UnitTest" => unit_test = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let mut results = Results::new();
    for outcome in outcomes.into_iter().filter(|outcome| !outcome.parent) {
        let id = match classes.get(&outcome.test_id) {
            Some(class) => {
                let name = outcome.name.strip_prefix(class.as_str()).and_then(|rest| rest.strip_prefix('.')).unwrap_or(&outcome.name);
                format!("{class}::{name}")
            }
            None => outcome.name,
        };
        record(&mut results, id, outcome.passed);
    }
    Ok(results)
}

fn attribute(start: &BytesStart<'_>, key: &str) -> Result<Option<String>, String> {
    let element = start.local_name();
    let element = element.as_ref();
    let found = start.try_get_attribute(key).map_err(|error| format!("atributo inválido em <{element}>: {error}"))?;
    found
        .map(|value| value.normalized_value(XmlVersion::Implicit1_0).map(std::borrow::Cow::into_owned))
        .transpose()
        .map_err(|error| format!("atributo {key} inválido em <{element}>: {error}"))
}

/// `classname::name`; sem `classname` (ou vazio), só o `name`.
fn test_id(start: &BytesStart<'_>) -> Result<String, String> {
    let name = attribute(start, "name")?.ok_or_else(|| "<testcase> sem name".to_owned())?;
    Ok(match attribute(start, "classname")?.filter(|classname| !classname.is_empty()) {
        Some(classname) => format!("{classname}::{name}"),
        None => name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trx_from_xunit_uses_the_class_and_the_short_name() {
        let xml = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
            "<TestRun xmlns=\"http://microsoft.com/schemas/VisualStudio/TeamTest/2010\"><Results>",
            "<UnitTestResult testId=\"a\" testName=\"App.Tests.Soma.Dobra(x: 1)\" outcome=\"Passed\" />",
            "<UnitTestResult testId=\"a2\" testName=\"App.Tests.Soma.Dobra(x: 2)\" outcome=\"Failed\"><Output><ErrorInfo><Message>m</Message></ErrorInfo></Output></UnitTestResult>",
            "<UnitTestResult testId=\"b\" testName=\"App.Tests.Soma.Ignorado\" outcome=\"NotExecuted\" />",
            "<UnitTestResult testId=\"c\" testName=\"Linhas\" outcome=\"Failed\"><InnerResults>",
            "<UnitTestResult testId=\"c\" testName=\"Linhas (1)\" outcome=\"Passed\" />",
            "<UnitTestResult testId=\"c\" testName=\"Linhas (2)\" outcome=\"Failed\" />",
            "</InnerResults></UnitTestResult>",
            "</Results><TestDefinitions>",
            "<UnitTest name=\"Dobra\" id=\"a\"><TestMethod className=\"App.Tests.Soma\" name=\"Dobra\" /></UnitTest>",
            "<UnitTest name=\"Dobra\" id=\"a2\"><TestMethod className=\"App.Tests.Soma\" name=\"Dobra\" /></UnitTest>",
            "<UnitTest name=\"Ignorado\" id=\"b\"><TestMethod className=\"App.Tests.Soma\" name=\"Ignorado\" /></UnitTest>",
            "<UnitTest name=\"Linhas\" id=\"c\"><TestMethod className=\"App.Tests.Mstest\" name=\"Linhas\" /></UnitTest>",
            "</TestDefinitions></TestRun>",
        );
        let results = parse(xml).unwrap();
        let expected: Results = [
            ("App.Tests.Soma::Dobra(x: 1)", true),
            ("App.Tests.Soma::Dobra(x: 2)", false),
            ("App.Tests.Soma::Ignorado", false),
            ("App.Tests.Mstest::Linhas (1)", true),
            ("App.Tests.Mstest::Linhas (2)", false),
        ]
        .into_iter()
        .map(|(id, passed)| (id.to_owned(), passed))
        .collect();
        assert_eq!(results, expected);
    }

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
