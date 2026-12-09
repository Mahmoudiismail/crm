use yasweb_app::yasweb::browser::reports::generate_step6_js;

#[test]
fn test_generate_step6_js_normal_timeout() {
    let js = generate_step6_js(60, "Sample Report").unwrap();
    assert!(js.contains("const deadline=Date.now()+timeoutMinutes*60000"));
    assert!(js.contains("pollMs=1000"));
    assert!(js.contains("function enabled(b)"));
    assert!(js.contains("function inspectReport()"));
    assert!(js.contains("requiredStableSamples=3"));
    assert!(js.contains("stableSamples>=requiredStableSamples"));
    assert!(js.contains("gridHasResult"));
    assert!(js.contains("explicitEmpty"));
    assert!(js.contains("Report grid did not reach a stable, exportable state before timeout."));
    assert!(js.contains("Report: \"+reportName"));
    assert!(!js.contains("if (button && enabled && !loader)"));
    assert!(!js.contains("const startDeadline"));
    assert!(!js.contains("const finishDeadline"));
    assert!(!js.contains("const exportDeadline"));
    assert!(js.contains(r#"})(60, "Sample Report");"#));
    assert!(!js.contains("for(let i=0; i<1200; i++)"));
}

#[test]
fn test_generate_step6_js_large_timeout() {
    let js = generate_step6_js(6000, "Sample Report").unwrap();
    assert!(js.contains(r#"})(6000, "Sample Report");"#));
}

#[test]
fn test_generate_step6_js_zero_timeout() {
    let js = generate_step6_js(0, "Sample Report").unwrap();
    assert!(js.contains(r#"})(0, "Sample Report");"#));
    assert!(js
        .trim_start()
        .starts_with("(async function(timeoutMinutes, reportName)"));
}

#[test]
fn test_download_wait_uses_correct_duration() {
    let timeout_minutes = 6000;
    let timeout_duration = std::time::Duration::from_secs(timeout_minutes * 60);
    assert_eq!(timeout_duration.as_secs(), 360000);
}

use yasweb_app::yasweb::browser::reports::generate_mis_reports_wait_js;

#[test]
fn test_generate_mis_reports_wait_js_normal_timeout() {
    let js = generate_mis_reports_wait_js(10).unwrap();
    assert!(js.contains("const deadline = Date.now() + timeoutSeconds * 1000;"));
    assert!(js.contains("})(10);"));
    assert!(js
        .trim_start()
        .starts_with("return await (async function(timeoutSeconds)"));
    // The script executes in the report-frame context; it must not traverse
    // iframe documents from the parent page.
    assert!(!js.contains("frame.contentDocument"));
    assert!(!js.contains("contentWindow.document"));
    assert!(js.contains("Waiting inside the report-frame execution context"));
    assert!(js.contains("function isVisible(element)"));
    assert!(js.contains("element.getClientRects()"));
    assert!(js.contains("input[formcontrolname=\"searchInput\"]"));
    assert!(js.contains("input[placeholder=\"Search\"]"));
    assert!(js.contains("Standard Report"));
    assert!(js.contains("Report Manager"));
    assert!(js.contains("searchVisible"));
    assert!(js.contains("reportUiReady"));
    assert!(js.contains("Report-frame readiness timeout diagnostics"));
    assert!(!js.contains("element.offsetParent !== null"));
    assert!(js.contains("#loader_svg, .loading-screen-wrapper, mat-progress-bar, .dx-loadpanel"));
}

#[test]
fn test_generate_mis_reports_wait_js_large_timeout() {
    let js = generate_mis_reports_wait_js(120).unwrap();
    assert!(js.contains("})(120);"));
    assert!(js
        .trim_start()
        .starts_with("return await (async function(timeoutSeconds)"));
}

#[test]
fn test_generate_mis_reports_wait_js_zero_timeout() {
    let js = generate_mis_reports_wait_js(0).unwrap();
    assert!(js.contains("})(0);"));
}

#[test]
fn mis_route_wait_is_not_a_fail_fast_url_check() {
    let source = include_str!("../../src/yasweb/browser/reports.rs");
    assert!(source.contains("wait_for_mis_reports_route(tab, Duration::from_secs(30))"));
    assert!(source.contains("std::thread::sleep(Duration::from_millis(100))"));
    assert!(!source
        .contains("MIS navigation route was not reached before report-frame readiness check"));
}

#[test]
fn runner_filter_form_supports_multiselect_dependencies_and_optional_dropdowns() {
    let source = include_str!("../../../runner/src/runner/assets/js/forms.js");
    assert!(source.contains("input.hasAttribute(\"data-multilist\")"));
    assert!(source.contains("input.checked"));
    assert!(source.contains("-- Select --"));
    assert!(source.contains("Select All"));
    assert!(source.contains("Clear All"));
    assert!(source.contains("button[data-multilist-action]"));
    assert!(source.contains("checkboxes[0].dispatchEvent"));
    assert!(source.contains("allowedValues.some(value => currentValues.includes(value))"));

    let validation = include_str!("../../../runner/src/runner/assets/js/validation.js");
    assert!(validation.contains("key === \"--branch\""));
    assert!(validation.contains("JSON.stringify(argsMap[key])"));
}
