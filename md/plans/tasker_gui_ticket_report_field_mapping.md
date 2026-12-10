# Tasker GUI Ticket Report Field Mapping

## Goal
Correct the final Tasker report projection for GUI ticket exports so it uses the CRM API's populated fields, includes the established Team and Month columns, and keeps the original CRM download untouched.

## Agreed behavior
- Use `branch.name` for the report's Branch value; never expose `branch_id` as the branch name.
- Map Gender from `contact.gender.name`, Source from `event.event_source.name`, Department from `department.name`, Outcome from `event.outcome.name`, and CF Reason from `custom_fields.remark_reason_name`.
- Map `doctor_name` to the Doctor column only. Do not also populate CF Doctor Name.
- Include the established Tasker Team value and derived Month (`MMM-yyyy`) in the final GUI ticket report.
- Keep the existing 30 report columns and their order, appending Team and Month as the final two columns.
- Keep report fields blank when the source export has no usable value. Do not derive an exact Age from birth_year or invent values for absent fields.
- Continue retaining all CRM API fields in the downloaded source CSV. Field selection and presentation remain Tasker's responsibility.
- Do not alter GUI ticket row filtering, Team authority/fallback rules, email attachment generation, or non-GUI report behavior.

## Implementation
1. Extend the GUI ticket report projection in `apps/tasker/src/tasker/csv_task/writer.rs` with the corrected source aliases and Team/Month output columns.
2. Prefer populated GUI source fields where multiple aliases exist, so blank legacy/duplicate fields cannot mask populated nested API values.
3. Add a regression test covering branch name vs. branch UUID, nested Gender/Source/Outcome/CF Reason, Doctor placement, Team, Month, and blank fields.
4. Update `md/TASKER.md` to document the final GUI ticket report schema behavior and confirm that source exports remain unchanged.

## Verification
- Review the complete code and documentation diff.
- Rely on the repository's GitHub Actions CI for Rust formatting/tests/build checks; do not claim checks passed until CI reports success.
