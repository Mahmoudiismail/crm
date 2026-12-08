use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashMap;

#[derive(Debug, Serialize, Clone, PartialEq, Default)]
pub struct DateKeyConfig {
    pub key: String,
    pub format: String,
}

impl<'de> Deserialize<'de> for DateKeyConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum DateKeyConfigOpt {
            String(String),
            Struct { key: String, format: String },
        }

        let opt = DateKeyConfigOpt::deserialize(deserializer)?;
        match opt {
            DateKeyConfigOpt::String(s) => Ok(DateKeyConfig {
                key: s,
                format: "".to_string(),
            }),
            DateKeyConfigOpt::Struct { key, format } => Ok(DateKeyConfig { key, format }),
        }
    }
}

impl YaswebConfig {
    /// Finalize runtime-derived fields, such as healing empty date formats.
    /// Returns true if the configuration was modified.
    pub fn finalize_runtime_fields(&mut self) -> bool {
        let mut config_updated = false;

        for report in self.reports.values_mut() {
            let configured_filter_keys = report
                .filters
                .keys()
                .chain(report.filter_options.keys())
                .cloned()
                .collect::<Vec<_>>();
            for filter_key in configured_filter_keys {
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    report.filter_settings.entry(filter_key)
                {
                    entry.insert(FilterSettings::default());
                    config_updated = true;
                }
            }
            for date_key in report
                .start_date_key
                .iter()
                .chain(report.end_date_key.iter())
                .map(|key| &key.key)
            {
                if !report.filter_settings.contains_key(date_key) {
                    report.filter_settings.insert(
                        date_key.clone(),
                        FilterSettings {
                            mandatory: Some(true),
                            default: None,
                        },
                    );
                    config_updated = true;
                }
            }
            let force_standard_report_format = report.report_type == "Standard Report";
            let (default_start_fmt, default_end_fmt) = match report.report_type.as_str() {
                "Report Manager" => ("%d-%b-%Y".to_string(), "%d-%b-%Y".to_string()),
                "Standard Report" => ("%d-%b-%Y 00:00".to_string(), "%d-%b-%Y 23:59".to_string()),
                _ => ("%d-%m-%Y 00:00".to_string(), "%d-%m-%Y 23:59".to_string()),
            };

            if let Some(ref mut sk) = report.start_date_key {
                if (force_standard_report_format || sk.format.is_empty())
                    && sk.format != default_start_fmt
                {
                    sk.format = default_start_fmt.clone();
                    config_updated = true;
                }
            }
            if let Some(ref mut ek) = report.end_date_key {
                if (force_standard_report_format || ek.format.is_empty())
                    && ek.format != default_end_fmt
                {
                    ek.format = default_end_fmt.clone();
                    config_updated = true;
                }
            }
        }

        config_updated
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.url.trim().is_empty() {
            anyhow::bail!("url cannot be empty");
        }
        // Export settings are deliberately ignored by Browser mode.
        if self.api {
            match self.export.format.trim().to_ascii_lowercase().as_str() {
                "xlsx" | "csv" => {}
                other => anyhow::bail!(
                    "Unsupported Yasweb API export format '{}'; expected 'xlsx' or 'csv'.",
                    other
                ),
            }
            if self.export.format.trim().eq_ignore_ascii_case("xlsx") {
                let max_rows = self.export.xlsx.max_rows_per_sheet;
                if !(1..=1_048_568).contains(&max_rows) {
                    anyhow::bail!(
                        "Yasweb API XLSX max_rows_per_sheet must be between 1 and 1048568."
                    );
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct FilterSettings {
    #[serde(default)]
    pub mandatory: Option<bool>,
    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ReportConfig {
    pub report_type: String,
    #[serde(default)]
    pub filters: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub filter_options: HashMap<String, Vec<String>>,
    /// Per-filter validation and fallback settings; absent in legacy configs.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub filter_settings: HashMap<String, FilterSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date_key: Option<DateKeyConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date_key: Option<DateKeyConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_path: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DiscoveredReportFilters {
    pub names: Vec<String>,
    pub options: HashMap<String, Vec<String>>,
}

/// Resolve explicit runtime values over saved values and defaults, then validate
/// every mandatory filter before either execution engine is started.
pub fn resolve_report_filters(
    report_name: &str,
    report: &ReportConfig,
    overrides: &HashMap<String, String>,
) -> anyhow::Result<HashMap<String, String>> {
    fn normalized(value: &str) -> String {
        value
            .replace('_', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }

    let mut resolved = report.filters.clone();
    for (key, value) in overrides {
        let existing = resolved
            .keys()
            .find(|candidate| normalized(candidate) == normalized(key))
            .cloned()
            .unwrap_or_else(|| key.clone());
        resolved.insert(existing, value.clone());
    }

    for (key, settings) in &report.filter_settings {
        let actual_key = resolved
            .keys()
            .find(|candidate| normalized(candidate) == normalized(key))
            .cloned()
            .unwrap_or_else(|| key.clone());
        let current = resolved
            .get(&actual_key)
            .map(String::as_str)
            .unwrap_or_default();
        if current.trim().is_empty() {
            if let Some(default) = settings
                .default
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                resolved.insert(actual_key.clone(), default.to_string());
            }
        }
        if settings.mandatory.unwrap_or(false)
            && resolved
                .get(&actual_key)
                .is_none_or(|value| value.trim().is_empty())
        {
            anyhow::bail!(
                "Yasweb report '{}' cannot start: mandatory filter '{}' has no value and no non-empty Default.",
                report_name,
                key
            );
        }
    }

    Ok(resolved)
}

impl DiscoveredReportFilters {
    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.options.is_empty()
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct ApiExportConfig {
    /// API-generated report format: "xlsx" (default) or "csv".
    pub format: String,
    pub xlsx: XlsxExportConfig,
}
impl Default for ApiExportConfig {
    fn default() -> Self {
        Self {
            format: "xlsx".to_string(),
            xlsx: XlsxExportConfig::default(),
        }
    }
}
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct XlsxExportConfig {
    /// Split oversized API reports across worksheets instead of failing.
    pub split_worksheets: bool,
    /// Maximum report data rows per worksheet, excluding metadata/header/footer.
    pub max_rows_per_sheet: usize,
}
impl Default for XlsxExportConfig {
    fn default() -> Self {
        Self {
            split_worksheets: true,
            max_rows_per_sheet: 1_000_000,
        }
    }
}
#[derive(Serialize, Deserialize, Clone)]
pub struct YaswebConfig {
    pub url: String,
    /// Select the direct MIS API engine instead of browser/iframe automation.
    #[serde(default, rename = "Api", alias = "api")]
    pub api: bool,
    /// Output options used only by the direct MIS API engine.
    #[serde(default)]
    pub export: ApiExportConfig,
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub keep_open: bool,
    /// Persist authenticated page and iframe HTML; enabled by default.
    #[serde(
        default = "default_save_html_diagnostics",
        skip_serializing_if = "is_false"
    )]
    pub save_html_diagnostics: bool,
    #[serde(default = "default_timeout_minutes")]
    pub timeout_minutes: u64,
    /// Maximum number of report operations running at once across the selected engine.
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub reports: HashMap<String, ReportConfig>,
    /// Stable insertion order for configured and newly discovered reports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub report_order: Vec<String>,
    #[serde(default = "default_stdout_log_level")]
    pub log_stdout_level: String,
    #[serde(default = "default_file_log_level")]
    pub log_file_level: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_path: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn default_save_html_diagnostics() -> bool {
    true
}

fn default_timeout_minutes() -> u64 {
    60
}

fn default_concurrency() -> usize {
    6
}

fn default_stdout_log_level() -> String {
    "DEBUG".to_string()
}

fn default_file_log_level() -> String {
    "TRACE".to_string()
}

impl Default for YaswebConfig {
    fn default() -> Self {
        Self {
            url: "https://example.com/".to_string(),
            api: false,
            export: ApiExportConfig::default(),
            username: "".to_string(),
            password: None,
            headless: false,
            keep_open: false,
            save_html_diagnostics: true,
            timeout_minutes: 60,
            concurrency: 6,
            reports: HashMap::new(),
            report_order: Vec::new(),
            log_stdout_level: "DEBUG".to_string(),
            log_file_level: "TRACE".to_string(),
            download_path: None,
        }
    }
}

impl std::fmt::Debug for YaswebConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YaswebConfig")
            .field("url", &self.url)
            .field("api", &self.api)
            .field("export", &self.export)
            .field(
                "username",
                &if self.username.is_empty() {
                    ""
                } else {
                    "***REDACTED***"
                },
            )
            .field(
                "password",
                &self.password.as_ref().map(|_| "***REDACTED***"),
            )
            .field("headless", &self.headless)
            .field("keep_open", &self.keep_open)
            .field("save_html_diagnostics", &self.save_html_diagnostics)
            .field("timeout_minutes", &self.timeout_minutes)
            .field("concurrency", &self.concurrency)
            .field("reports", &self.reports)
            .field("log_stdout_level", &self.log_stdout_level)
            .field("log_file_level", &self.log_file_level)
            .field("download_path", &self.download_path)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_export_defaults_and_legacy_config_compatibility() {
        assert_eq!(ApiExportConfig::default().format, "xlsx");
        assert!(ApiExportConfig::default().xlsx.split_worksheets);
        assert_eq!(
            ApiExportConfig::default().xlsx.max_rows_per_sheet,
            1_000_000
        );
        let legacy: YaswebConfig = serde_json::from_str(
            r#"{ "url": "https://example.test/", "username": "test", "reports": {} }"#,
        )
        .unwrap();
        assert_eq!(legacy.export, ApiExportConfig::default());
    }

    #[test]
    fn api_export_config_accepts_csv_and_xlsx_split_options() {
        let config: YaswebConfig = serde_json::from_str(
            r#"{
                "url":"https://example.test/","username":"test","Api":true,
                "export":{"format":"csv","xlsx":{"split_worksheets":false,"max_rows_per_sheet":500000}},
                "reports":{}
            }"#,
        ).unwrap();
        assert_eq!(config.export.format, "csv");
        assert!(!config.export.xlsx.split_worksheets);
        assert_eq!(config.export.xlsx.max_rows_per_sheet, 500_000);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn invalid_api_export_format_is_rejected_only_in_api_mode() {
        let mut browser_config = YaswebConfig {
            api: false,
            ..YaswebConfig::default()
        };
        browser_config.export.format = "pdf".to_string();
        assert!(
            browser_config.validate().is_ok(),
            "Browser mode must ignore API export settings"
        );

        let mut api_config = YaswebConfig {
            api: true,
            ..YaswebConfig::default()
        };
        api_config.export.format = "pdf".to_string();
        assert!(api_config.validate().is_err());
    }

    #[test]
    fn api_xlsx_row_limit_must_be_valid_when_xlsx_is_selected() {
        let mut config = YaswebConfig {
            api: true,
            ..YaswebConfig::default()
        };
        config.export.xlsx.max_rows_per_sheet = 0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn api_mode_defaults_to_browser_for_legacy_configs_and_accepts_api_key() {
        assert!(!YaswebConfig::default().api);
        let legacy: YaswebConfig = serde_json::from_str(
            r#"{ "url": "https://example.test/", "username": "test", "reports": {} }"#,
        )
        .unwrap();
        assert!(!legacy.api);

        let enabled: YaswebConfig = serde_json::from_str(
            r#"{ "url": "https://example.test/", "username": "test", "Api": true, "reports": {} }"#,
        )
        .unwrap();
        assert!(enabled.api);
        let serialized = serde_json::to_value(enabled).unwrap();
        assert!(serialized["Api"].as_bool().unwrap());
    }

    #[test]
    fn report_config_accepts_legacy_files_without_filter_options() {
        let report: ReportConfig =
            serde_json::from_str(r#"{"report_type":"Report Manager","filters":{"Hospital":""}}"#)
                .unwrap();
        assert!(report.filter_options.is_empty());
        assert!(report.filter_settings.is_empty());
    }

    #[test]
    fn html_diagnostics_are_enabled_by_default_and_for_legacy_configs() {
        assert!(YaswebConfig::default().save_html_diagnostics);
        let config: YaswebConfig = serde_json::from_str(
            r#"{"url":"https://example.test/","username":"test","reports":{}}"#,
        )
        .unwrap();
        assert!(config.save_html_diagnostics);
        assert!(
            serde_json::to_value(config).unwrap()["save_html_diagnostics"]
                .as_bool()
                .unwrap()
        );
    }

    #[test]
    fn html_diagnostics_can_be_disabled_explicitly() {
        let config: YaswebConfig = serde_json::from_str(
            r#"{"url":"https://example.test/","username":"test","save_html_diagnostics":false,"reports":{}}"#,
        )
        .unwrap();
        assert!(!config.save_html_diagnostics);
        assert!(serde_json::to_value(config)
            .unwrap()
            .get("save_html_diagnostics")
            .is_none());
    }

    #[test]
    fn concurrency_is_configurable_and_defaults_to_six() {
        assert_eq!(YaswebConfig::default().concurrency, 6);
        let config: YaswebConfig = serde_json::from_str(
            r#"{"url":"https://example.test/","username":"test","concurrency":4,"reports":{}}"#,
        )
        .unwrap();
        assert_eq!(config.concurrency, 4);
        assert_eq!(serde_json::to_value(config).unwrap()["concurrency"], 4);
    }

    fn report_with_date_keys(
        report_type: &str,
        start_format: &str,
        end_format: &str,
    ) -> YaswebConfig {
        let mut reports = HashMap::new();
        reports.insert(
            "Example".to_string(),
            ReportConfig {
                report_type: report_type.to_string(),
                filters: HashMap::new(),
                filter_options: HashMap::new(),
                filter_settings: HashMap::new(),
                start_date_key: Some(DateKeyConfig {
                    key: "FromDate".to_string(),
                    format: start_format.to_string(),
                }),
                end_date_key: Some(DateKeyConfig {
                    key: "ToDate".to_string(),
                    format: end_format.to_string(),
                }),
                download_path: None,
            },
        );
        YaswebConfig {
            reports,
            ..YaswebConfig::default()
        }
    }

    #[test]
    fn standard_report_defaults_to_full_day_abbreviated_month_format_for_both_keys() {
        let mut config = report_with_date_keys("Standard Report", "", "");
        assert!(config.finalize_runtime_fields());
        let report = &config.reports["Example"];
        assert_eq!(
            report.start_date_key.as_ref().unwrap().format,
            "%d-%b-%Y 00:00"
        );
        assert_eq!(
            report.end_date_key.as_ref().unwrap().format,
            "%d-%b-%Y 23:59"
        );
        assert!(!config.finalize_runtime_fields());
    }

    #[test]
    fn standard_report_overrides_custom_date_formats_with_full_day_boundaries() {
        let mut config = report_with_date_keys("Standard Report", "%d-%b-%Y", "%d-%b-%Y");
        assert!(config.finalize_runtime_fields());
        let report = &config.reports["Example"];
        assert_eq!(
            report.start_date_key.as_ref().unwrap().format,
            "%d-%b-%Y 00:00"
        );
        assert_eq!(
            report.end_date_key.as_ref().unwrap().format,
            "%d-%b-%Y 23:59"
        );
    }

    #[test]
    fn report_manager_keeps_abbreviated_month_date_format() {
        let mut config = report_with_date_keys("Report Manager", "", "");
        assert!(config.finalize_runtime_fields());
        let report = &config.reports["Example"];
        assert_eq!(report.start_date_key.as_ref().unwrap().format, "%d-%b-%Y");
        assert_eq!(report.end_date_key.as_ref().unwrap().format, "%d-%b-%Y");
    }

    #[test]
    fn explicit_date_formats_are_preserved_for_other_report_types() {
        let mut config = report_with_date_keys("Custom Report", "dd-mm-yyyy", "yyyy/mm/dd");
        // Legacy date keys are migrated to mandatory filter settings even when
        // their explicit formats are already populated.
        assert!(config.finalize_runtime_fields());
        let report = &config.reports["Example"];
        assert_eq!(report.start_date_key.as_ref().unwrap().format, "dd-mm-yyyy");
        assert_eq!(report.end_date_key.as_ref().unwrap().format, "yyyy/mm/dd");
        assert_eq!(report.filter_settings["FromDate"].mandatory, Some(true));
        assert_eq!(report.filter_settings["ToDate"].mandatory, Some(true));
        assert!(!config.finalize_runtime_fields());
    }

    #[test]
    fn standard_report_uses_day_abbreviated_month_and_full_day_time_boundaries() {
        let mut config = report_with_date_keys("Standard Report", "", "");
        assert!(config.finalize_runtime_fields());
        let report = config.reports.get("Example").unwrap();
        assert_eq!(
            report.start_date_key.as_ref().unwrap().format,
            "%d-%b-%Y 00:00"
        );
        assert_eq!(
            report.end_date_key.as_ref().unwrap().format,
            "%d-%b-%Y 23:59"
        );
    }

    #[test]
    fn empty_report_filter_values_survive_config_round_trip() {
        let mut report = report_with_date_keys("Standard Report", "", "")
            .reports
            .remove("Example")
            .unwrap();
        report.filters.insert("Hospital".to_string(), String::new());
        let serialized = serde_json::to_string(&report).unwrap();
        let restored: ReportConfig = serde_json::from_str(&serialized).unwrap();
        assert!(restored.filters.contains_key("Hospital"));
        assert_eq!(restored.filters["Hospital"], "");
    }

    #[test]
    fn legacy_filter_settings_migrate_idempotently_without_changing_values_or_options() {
        let mut config: YaswebConfig = serde_json::from_str(
            r#"{"url":"https://example.test/","username":"test","reports":{"OPD":{"report_type":"Report Manager","filters":{"Hospital":"Fakeeh","Region":""},"filter_options":{"Hospital":["Fakeeh","Neom"]}}}}"#,
        ).unwrap();
        assert!(config.finalize_runtime_fields());
        let report = &config.reports["OPD"];
        assert_eq!(report.filters["Hospital"], "Fakeeh");
        assert_eq!(report.filter_options["Hospital"], vec!["Fakeeh", "Neom"]);
        assert_eq!(report.filter_settings["Hospital"].mandatory, None);
        assert_eq!(report.filter_settings["Hospital"].default, None);
        let serialized = serde_json::to_value(&config).unwrap();
        assert_eq!(
            serialized["reports"]["OPD"]["filter_settings"]["Hospital"]["Mandatory"],
            serde_json::Value::Null
        );
        assert_eq!(
            serialized["reports"]["OPD"]["filter_settings"]["Hospital"]["Default"],
            serde_json::Value::Null
        );
        let restored: YaswebConfig = serde_json::from_value(serialized).unwrap();
        assert_eq!(
            restored.reports["OPD"].filter_settings["Hospital"].mandatory,
            None
        );
        assert!(!config.finalize_runtime_fields());
    }

    #[test]
    fn filter_settings_use_mandatory_and_default_config_keys() {
        let value = serde_json::to_value(FilterSettings {
            mandatory: Some(true),
            default: Some("Fakeeh".to_string()),
        })
        .unwrap();
        assert_eq!(value["Mandatory"], true);
        assert_eq!(value["Default"], "Fakeeh");
    }

    #[test]
    fn legacy_date_keys_migrate_to_mandatory_filter_settings() {
        let mut config = report_with_date_keys("Report Manager", "", "");
        assert!(config.finalize_runtime_fields());
        let report = &config.reports["Example"];
        assert_eq!(report.filter_settings["FromDate"].mandatory, Some(true));
        assert_eq!(report.filter_settings["ToDate"].mandatory, Some(true));
    }

    #[test]
    fn mandatory_filter_uses_default_and_explicit_value_takes_precedence() {
        let report = ReportConfig {
            report_type: "Report Manager".to_string(),
            filters: HashMap::from([("Hospital".to_string(), String::new())]),
            filter_options: HashMap::new(),
            filter_settings: HashMap::from([(
                "Hospital".to_string(),
                FilterSettings {
                    mandatory: Some(true),
                    default: Some("Fakeeh".to_string()),
                },
            )]),
            start_date_key: None,
            end_date_key: None,
            download_path: None,
        };
        let resolved = resolve_report_filters("OPD", &report, &HashMap::new()).unwrap();
        assert_eq!(resolved["Hospital"], "Fakeeh");
        let explicit = resolve_report_filters(
            "OPD",
            &report,
            &HashMap::from([("Hospital".to_string(), "Neom".to_string())]),
        )
        .unwrap();
        assert_eq!(explicit["Hospital"], "Neom");
    }

    #[test]
    fn mandatory_filter_without_value_or_default_fails_and_optional_empty_is_allowed() {
        let mandatory = ReportConfig {
            report_type: "Report Manager".to_string(),
            filters: HashMap::from([("Region".to_string(), String::new())]),
            filter_options: HashMap::new(),
            filter_settings: HashMap::from([(
                "Region".to_string(),
                FilterSettings {
                    mandatory: Some(true),
                    default: None,
                },
            )]),
            start_date_key: None,
            end_date_key: None,
            download_path: None,
        };
        let error = resolve_report_filters("OPD", &mandatory, &HashMap::new()).unwrap_err();
        assert!(error.to_string().contains("OPD"));
        assert!(error.to_string().contains("Region"));

        let optional = ReportConfig {
            filter_settings: HashMap::from([("Region".to_string(), FilterSettings::default())]),
            ..mandatory
        };
        assert_eq!(
            resolve_report_filters("OPD", &optional, &HashMap::new()).unwrap()["Region"],
            ""
        );
    }

    #[test]
    fn zero_concurrency_means_unlimited_and_is_valid() {
        let config = YaswebConfig {
            concurrency: 0,
            ..YaswebConfig::default()
        };
        assert!(config.validate().is_ok());
    }
}
