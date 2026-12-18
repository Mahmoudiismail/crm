  function isFixedDate(str) {
      return str && /^\d{4}-\d{2}-\d{2}$/.test(str.trim());
  }

  function normalizeDateExpression(value) {
      const trimmed = (value || "").trim();
      // Keep fixed ISO dates intact; hyphens are part of the date, not separators.
      if (isFixedDate(trimmed)) return trimmed;
      const normalized = trimmed.toLowerCase().replace(/[_-]+/g, " ").replace(/\s+/g, " ");
      const aliases = {
          "end of month": "eomonth",
          "end of current month": "eomonth",
          "beginning of month": "beginning_of_month",
          "beginning of previous month": "beginning_of_prev_month"
      };
      return aliases[normalized] || normalized;
  }

  function updateAppPreview(contentDiv) {
      const previewContainer = contentDiv.querySelector(".app-preview-contents");
      if (!previewContainer) return;

      const pmSelect = contentDiv.querySelector(".app-period-mode");
      const sdModeSelect = contentDiv.querySelector(".app-start-date-mode");
      const sdFixed = contentDiv.querySelector(".app-start-date-fixed");
      const sdDyn = contentDiv.querySelector(".app-start-date-dyn");

      const edModeSelect = contentDiv.querySelector(".app-end-date-mode");
      const edFixed = contentDiv.querySelector(".app-end-date-fixed");
      const edDyn = contentDiv.querySelector(".app-end-date-dyn");

      const appIdInput = contentDiv.querySelector(".app-id-hidden");
      const startDateArg = contentDiv.querySelector(".app-start-date-arg");
      const endDateArg = contentDiv.querySelector(".app-end-date-arg");

      const periodization = contentDiv.querySelector(".app-periodization-container");
      const periodizationVisible = periodization &&
          !periodization.classList.contains("hidden") &&
          periodization.style.display !== "none";
      let startDateVal = "";
      if (periodizationVisible && sdModeSelect) {
          startDateVal = sdModeSelect.value === "fixed" ? (sdFixed ? sdFixed.value : "") : (sdDyn ? sdDyn.value : "");
      }
      let endDateVal = "";
      if (periodizationVisible && edModeSelect) {
          endDateVal = edModeSelect.value === "fixed" ? (edFixed ? edFixed.value : "") : (edDyn ? edDyn.value : "");
      }

      const formData = new URLSearchParams();
      if (pmSelect) formData.append("period_mode", pmSelect.value);
      if (startDateVal) formData.append("start_date", startDateVal);
      if (endDateVal) formData.append("end_date", endDateVal);
      if (startDateArg) formData.append("start_date_arg", startDateArg.value);
      if (endDateArg) formData.append("end_date_arg", endDateArg.value);
      if (appIdInput) formData.append("app_id", appIdInput.value);

      const dynContainer = contentDiv.querySelector(".app-dynamic-inputs");
      const argsHidden = contentDiv.querySelector(".app-args-hidden");
      if (dynContainer && argsHidden) {
          // Do not replace persisted arguments while the app manifest is still loading.
          if (dynContainer.dataset.manifestLoaded === "true") {
              window.validation.serializeExternalApp(dynContainer, argsHidden);
          }
          formData.append("args", argsHidden.value);
      }

      const schedulesHidden = document.getElementById("schedules-hidden");
      if (schedulesHidden) {
          if (typeof window.buildSchedules === "function") {
              schedulesHidden.value = window.buildSchedules();
          }
          formData.append("schedules", schedulesHidden.value);
      }
      const enabledCheck = document.querySelector("input[name='enabled']");
      if (enabledCheck && enabledCheck.checked) formData.append("enabled", "on");
      const timeoutInput = document.querySelector("input[name='timeout_seconds']");
      if (timeoutInput) formData.append("timeout_seconds", timeoutInput.value);

      fetch("/api/tasks/preview", {
          method: "POST",
          headers: { "Content-Type": "application/x-www-form-urlencoded" },
          body: formData.toString()
      })
      .then(res => res.json())
      .then(data => {
          previewContainer.replaceChildren();
          if (!data.success) {
              const error = document.createElement("span");
              error.className = "text-red-600 font-semibold";
              error.textContent = data.error || "Validation error";
              previewContainer.appendChild(error);
              return;
          }
          if (!data.executions || data.executions.length === 0) {
              const empty = document.createElement("span");
              empty.className = "text-gray-500 italic";
              empty.textContent = "No upcoming executions";
              previewContainer.appendChild(empty);
              return;
          }

          const list = document.createElement("ul");
          list.className = "list-disc list-inside space-y-1";
          data.executions.forEach((item, idx) => {
              const entry = document.createElement("li");
              const number = document.createElement("span");
              number.className = "font-semibold text-emerald-900";
              number.textContent = `#${idx + 1}:`;
              entry.append(number, document.createTextNode(` ${item.scheduled_at_formatted ?? ""} `));

              const period = document.createElement("span");
              period.className = "text-gray-500";
              period.textContent = `(Period: ${item.period_start ?? ""} → ${item.period_end ?? ""})`;
              entry.appendChild(period);
              list.appendChild(entry);
          });
          previewContainer.appendChild(list);
      })
      .catch(err => {
          previewContainer.replaceChildren();
          const error = document.createElement("span");
          error.className = "text-amber-600";
          error.textContent = `Error loading preview: ${err?.message ?? "Unknown error"}`;
          previewContainer.appendChild(error);
      });
  }
(function () {
  const scheduleRows = document.getElementById("schedule-rows");

  const schedulesHidden = document.getElementById("schedules-hidden");
  const addScheduleBtn = document.getElementById("add-schedule-row");
  let scheduleIndex = scheduleRows ? scheduleRows.children.length : 0;

  function updateVisibility(row) {
    const kind = row.querySelector(".schedule-kind").value;
    row
      .querySelector(".schedule-interval")
      .classList.toggle("hidden", kind !== "interval");
    const scheduleSt = row.querySelector(".schedule-st");
    if (scheduleSt) {
      scheduleSt.classList.toggle("hidden", kind !== "interval" && kind !== "weekly" && kind !== "monthly");
    }
    row
      .querySelector(".schedule-once")
      .classList.toggle("hidden", kind !== "once");
    row
      .querySelector(".schedule-daily")
      .classList.toggle("hidden", kind !== "daily");
    row
      .querySelector(".schedule-weekly")
      .classList.toggle("hidden", kind !== "weekly");
    row
      .querySelector(".schedule-monthly")
      .classList.toggle("hidden", kind !== "monthly");
    const whContainer = row.querySelector(".schedule-wh");
    if (whContainer) {
      whContainer.classList.toggle(
        "hidden",
        kind !== "interval" && kind !== "daily",
      );
    }
  }

  function addScheduleRow() {
    const row = document.createElement("div");
    const existingSelect = document.querySelector(".schedule-wh-profile");
    let profileOptions = existingSelect ? existingSelect.innerHTML : "<option value=''>Custom (Use days below)</option>";
    if (!existingSelect && scheduleRows) {
      try {
        const profiles = JSON.parse(scheduleRows.getAttribute("data-profiles") || "[]");
        profiles.forEach((profile) => {
          const option = document.createElement("option");
          option.value = profile.id;
          option.textContent = profile.name;
          profileOptions += option.outerHTML;
        });
      } catch (err) {
        console.error("Failed to load working hours profiles", err);
      }
    }
    row.className = "flex flex-col gap-3 p-4 border border-gray-200 rounded-md bg-white";
    row.innerHTML = `
      <div class='flex flex-wrap items-end gap-3 w-full'>
          <div class='w-full sm:w-auto flex-1'>
              <label class='block text-xs font-medium text-gray-700 mb-1'>Type</label>
              <select class='schedule-kind shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2 bg-gray-50'>
                  <option value='interval'>Interval</option>
                  <option value='once'>Once</option>
                  <option value='daily'>Daily</option>
                  <option value='weekly'>Weekly</option>
                  <option value='monthly'>Monthly</option>
              </select>
          </div>
          <div class='schedule-interval w-full sm:w-auto flex-1'>
              <label class='block text-xs font-medium text-gray-700 mb-1'>Every</label>
              <select class='interval-value shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2'>
                  <option value='15m'>15m</option>
                  <option value='30m'>30m</option>
                  <option value='1h'>1h</option>
                  <option value='2h'>2h</option>
                  <option value='4h'>4h</option>
                  <option value='8h'>8h</option>
                  <option value='12h'>12h</option>
                  <option value='24h'>24h</option>
                  <option value='2d'>2d</option>
                  <option value='7d'>7d</option>
              </select>
          </div>
          <div class='schedule-once w-full sm:w-auto flex-1 hidden'>
              <label class='block text-xs font-medium text-gray-700 mb-1'>At</label>
              <input class='once-value shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='datetime-local'>
          </div>
          <div class='schedule-daily w-full sm:w-auto flex-1 hidden'>
              <label class='block text-xs font-medium text-gray-700 mb-1'>Times</label>
              <div class='daily-times-container flex flex-wrap gap-2 mb-2'></div>
              <button type='button' class='add-daily-time-btn inline-flex items-center px-2 py-1 border border-gray-300 text-xs font-medium rounded shadow-sm text-gray-700 bg-white hover:bg-gray-50 focus:outline-none'>+ Add Time</button>
              <input type='hidden' class='daily-value'>
          </div>
          <div class='schedule-weekly w-full sm:w-auto flex-1 hidden'>
              <label class='block text-xs font-medium text-gray-700 mb-1'>Day and Time</label>
              <div class='flex gap-2'>
                  <select class='weekly-day shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2'>
                      <option value='Monday'>Monday</option>
                      <option value='Tuesday'>Tuesday</option>
                      <option value='Wednesday'>Wednesday</option>
                      <option value='Thursday'>Thursday</option>
                      <option value='Friday'>Friday</option>
                      <option value='Saturday'>Saturday</option>
                      <option value='Sunday'>Sunday</option>
                  </select>
                  <input class='weekly-time shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='time'>
                  <input class='weekly-value' type='hidden'>
              </div>
          </div>
          <div class='schedule-monthly w-full sm:w-auto flex-1 hidden'>
              <label class='block text-xs font-medium text-gray-700 mb-1'>Day and Time (1-31 or -1)</label>
              <div class='flex gap-2'>
                  <input class='monthly-day shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='number' min='-1' max='31' placeholder='1'>
                  <input class='monthly-time shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='time'>
                  <input class='monthly-value' type='hidden'>
              </div>
          </div>
          <div class='schedule-st w-full sm:w-auto flex-1'>
            <label class='block text-xs font-medium text-gray-700 mb-1'>Start Time (Optional)</label>
            <input class='st-value shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2' type='time'>
          </div>
          <div>
              <button type='button' class='remove-schedule inline-flex items-center p-2 border border-transparent rounded-md shadow-sm text-white bg-red-600 hover:bg-red-700 focus:outline-none'>
                  <svg class='h-4 w-4' fill='none' stroke='currentColor' viewBox='0 0 24 24'><path stroke-linecap='round' stroke-linejoin='round' stroke-width='2' d='M19 7l-.867 12.142A2 2 0 0116.138 21H7.862a2 2 0 01-1.995-1.858L5 7m5 4v6m4-6v6m1-10V4a1 1 0 00-1-1h-4a1 1 0 00-1 1v3M4 7h16'></path></svg>
              </button>
          </div>
      </div>
      <div class='schedule-wh w-full bg-gray-50 p-3 rounded border border-gray-200'>
         <div class='mb-2'>
             <label class='block text-xs font-medium text-gray-700 mb-1'>Working Hours Profile</label>
             <select name='schedule_wh_profile_${scheduleIndex}' class='schedule-wh-profile shadow-sm focus:ring-emerald-500 focus:border-emerald-500 block w-full sm:text-sm border-gray-300 rounded-md border p-2 bg-white'>
                 ${profileOptions}
             </select>
         </div>
         <div class='flex items-center justify-between mb-2'>
             <span class='text-xs font-medium text-gray-700'>Working Hours (Optional, e.g. 09:00-17:00)</span>
         </div>
         <div class='grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 xl:grid-cols-4 gap-4 text-xs'>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Monday</label><div class='flex items-center gap-1'><input type='time' class='wh-mon-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-mon-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-mon'></div></div>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Tuesday</label><div class='flex items-center gap-1'><input type='time' class='wh-tue-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-tue-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-tue'></div></div>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Wednesday</label><div class='flex items-center gap-1'><input type='time' class='wh-wed-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-wed-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-wed'></div></div>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Thursday</label><div class='flex items-center gap-1'><input type='time' class='wh-thu-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-thu-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-thu'></div></div>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Friday</label><div class='flex items-center gap-1'><input type='time' class='wh-fri-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-fri-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-fri'></div></div>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Saturday</label><div class='flex items-center gap-1'><input type='time' class='wh-sat-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-sat-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-sat'></div></div>
             <div><label class='block text-gray-600 mb-1 font-semibold'>Sunday</label><div class='flex items-center gap-1'><input type='time' class='wh-sun-start block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='From'><span class='text-gray-400'>-</span><input type='time' class='wh-sun-end block w-full rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1' title='To'><input type='hidden' class='wh-sun'></div></div>
         </div>
      </div>
    `;

    const select = row.querySelector(".schedule-kind");
    select.addEventListener("change", () => updateVisibility(row));
    row.querySelector(".remove-schedule").addEventListener("click", () => {
      row.remove();
    });

    const profileSelect = row.querySelector(".schedule-wh-profile");
    if (profileSelect) {
        profileSelect.addEventListener("change", (e) => {
            const profilesJson = scheduleRows.getAttribute("data-profiles");
            if (profilesJson) {
                try {
                    const profiles = JSON.parse(profilesJson);
                    const selectedProfile = profiles.find(p => p.id === e.target.value);
                    const days = [
                      { key: "Monday", cls: ".wh-mon" },
                      { key: "Tuesday", cls: ".wh-tue" },
                      { key: "Wednesday", cls: ".wh-wed" },
                      { key: "Thursday", cls: ".wh-thu" },
                      { key: "Friday", cls: ".wh-fri" },
                      { key: "Saturday", cls: ".wh-sat" },
                      { key: "Sunday", cls: ".wh-sun" }
                    ];
                    if (selectedProfile && selectedProfile.days) {
                        days.forEach(day => {
                            const dayData = selectedProfile.days[day.key];
                            if (dayData) {
                                const startInput = row.querySelector(day.cls + "-start");
                                const endInput = row.querySelector(day.cls + "-end");
                                if (startInput) startInput.value = dayData.start;
                                if (endInput) endInput.value = dayData.end;
                            } else {
                                const startInput = row.querySelector(day.cls + "-start");
                                const endInput = row.querySelector(day.cls + "-end");
                                if (startInput) startInput.value = "";
                                if (endInput) endInput.value = "";
                            }
                        });
                    } else {
                        days.forEach(day => {
                            const startInput = row.querySelector(day.cls + "-start");
                            const endInput = row.querySelector(day.cls + "-end");
                            if (startInput) startInput.value = "";
                            if (endInput) endInput.value = "";
                        });
                    }
                } catch (err) {
                    console.error("Failed to apply working hours profile", err);
                }
            }
        });
    }

    // Add Daily Time logic
    const addDailyTimeBtn = row.querySelector('.add-daily-time-btn');
    if (addDailyTimeBtn) {
        addDailyTimeBtn.addEventListener('click', () => {
            const container = row.querySelector('.daily-times-container');
            const timeWrap = document.createElement('div');
            timeWrap.className = 'flex items-center gap-1';
            timeWrap.innerHTML = `
                <input type='time' class='block rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1 text-sm'>
                <button type='button' class='remove-daily-time text-red-500 hover:text-red-700 font-bold px-1'>&times;</button>
            `;
            timeWrap.querySelector('.remove-daily-time').addEventListener('click', () => {
                timeWrap.remove();
            });
            container.appendChild(timeWrap);
        });
    }

    scheduleRows.appendChild(row);
    updateVisibility(row);
    scheduleIndex++;
  }

  function getWorkingHours(row) {
    const wh = {};
    const days = [
      { key: "Monday", cls: ".wh-mon" },
      { key: "Tuesday", cls: ".wh-tue" },
      { key: "Wednesday", cls: ".wh-wed" },
      { key: "Thursday", cls: ".wh-thu" },
      { key: "Friday", cls: ".wh-fri" },
      { key: "Saturday", cls: ".wh-sat" },
      { key: "Sunday", cls: ".wh-sun" }
    ];
    let hasWh = false;
    for (const day of days) {
      const startVal = row.querySelector(day.cls + "-start").value.trim();
      const endVal = row.querySelector(day.cls + "-end").value.trim();
      if (startVal && endVal) {
          wh[day.key] = { start: startVal, end: endVal };
          hasWh = true;
          row.querySelector(day.cls).value = `${startVal}-${endVal}`;
      } else {
          row.querySelector(day.cls).value = "";
      }
    }
    return hasWh ? wh : null;
  }

  function buildSchedules() {
    if (!scheduleRows) return "";
    if (scheduleRows.children.length === 0) return "";
    const schedules = [];
    const rows = scheduleRows.querySelectorAll(".flex-col");
    for (const row of rows) {
      const kind = row.querySelector(".schedule-kind").value;
      const stVal = row.querySelector(".st-value").value.trim();
      let schedule = null;
      if (kind === "interval") {
        schedule = `interval:${row.querySelector(".interval-value").value}`;
      } else if (kind === "once") {
        schedule = `once:${row.querySelector(".once-value").value}`;
      } else if (kind === "daily") {
        // Collect times from all the time inputs in the daily container
        const timeInputs = Array.from(row.querySelectorAll('.daily-times-container input[type="time"]')).map(i => i.value).filter(v => v);
        const val = timeInputs.join(',');
        row.querySelector('.daily-value').value = val;
        schedule = `daily:${val}`;
      } else if (kind === "weekly") {
        const day = row.querySelector('.weekly-day').value;
        const time = row.querySelector('.weekly-time').value;
        const val = (day && time) ? `${day}@${time}` : "";
        row.querySelector('.weekly-value').value = val;
        schedule = `weekly:${val}`;
      } else if (kind === "monthly") {
        const day = row.querySelector('.monthly-day').value;
        const time = row.querySelector('.monthly-time').value;
        const val = (day && time) ? `${day}@${time}` : "";
        row.querySelector('.monthly-value').value = val;
        schedule = `monthly:${val}`;
      }


      let whStr = "";
      const profileSelect = row.querySelector(".schedule-wh-profile");
      if (profileSelect && profileSelect.value) {
          whStr = "; wh_profile: " + profileSelect.value;
      } else {
          if (kind === "interval" || kind === "daily" || kind === "weekly" || kind === "monthly") {
              const wh = getWorkingHours(row);
              if (wh) {
                  const parts = [];
                  for (const [day, range] of Object.entries(wh)) {
                      parts.push(`${day}=${range.start}-${range.end}`);
                  }
                  whStr = "; wh: " + parts.join(",");
              }
          }
      }

      if (stVal && (kind === "interval" || kind === "weekly" || kind === "monthly")) {
        schedule = schedule + "; st: " + stVal + whStr;
      } else {
        schedule = schedule + whStr;
      }
      schedules.push(schedule);
    }
    return schedules.join("\n");
  }

  // The live preview is defined outside this IIFE and needs the current
  // schedule form state, not the stale hidden field from the saved task.
  window.buildSchedules = buildSchedules;

  if (addScheduleBtn) {
    addScheduleBtn.addEventListener("click", addScheduleRow);
  }

  if (scheduleRows) {
    for (const row of scheduleRows.querySelectorAll(".flex-col")) {
      const select = row.querySelector(".schedule-kind");
      select.addEventListener("change", () => updateVisibility(row));
      row.querySelector(".remove-schedule").addEventListener("click", () => {
        row.remove();
      });

      const profileSelect = row.querySelector(".schedule-wh-profile");
      if (profileSelect) {
          profileSelect.addEventListener("change", (e) => {
              const profilesJson = scheduleRows.getAttribute("data-profiles");
              if (profilesJson) {
                  try {
                      const profiles = JSON.parse(profilesJson);
                      const selectedProfile = profiles.find(p => p.id === e.target.value);
                      if (selectedProfile && selectedProfile.days) {
                          const days = [
                            { key: "Monday", cls: ".wh-mon" },
                            { key: "Tuesday", cls: ".wh-tue" },
                            { key: "Wednesday", cls: ".wh-wed" },
                            { key: "Thursday", cls: ".wh-thu" },
                            { key: "Friday", cls: ".wh-fri" },
                            { key: "Saturday", cls: ".wh-sat" },
                            { key: "Sunday", cls: ".wh-sun" }
                          ];
                          days.forEach(day => {
                              const dayData = selectedProfile.days[day.key];
                              if (dayData) {
                                  const startInput = row.querySelector(day.cls + "-start");
                                  const endInput = row.querySelector(day.cls + "-end");
                                  if (startInput) startInput.value = dayData.start;
                                  if (endInput) endInput.value = dayData.end;
                              } else {
                                  const startInput = row.querySelector(day.cls + "-start");
                                  const endInput = row.querySelector(day.cls + "-end");
                                  if (startInput) startInput.value = "";
                                  if (endInput) endInput.value = "";
                              }
                          });
                      }
                  } catch (err) {
                      console.error("Failed to apply working hours profile", err);
                  }
              }
          });
      }

      const addDailyTimeBtn = row.querySelector('.add-daily-time-btn');
      if (addDailyTimeBtn) {
          addDailyTimeBtn.addEventListener('click', () => {
              const container = row.querySelector('.daily-times-container');
              const timeWrap = document.createElement('div');
              timeWrap.className = 'flex items-center gap-1';
              timeWrap.innerHTML = `
                  <input type='time' class='block rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1 text-sm'>
                  <button type='button' class='remove-daily-time text-red-500 hover:text-red-700 font-bold px-1'>&times;</button>
              `;
              timeWrap.querySelector('.remove-daily-time').addEventListener('click', () => {
                  timeWrap.remove();
              });
              container.appendChild(timeWrap);
          });

          // Re-hydrate daily times logic if value exists
          const hiddenVal = row.querySelector('.daily-value');
          if (hiddenVal && hiddenVal.value) {
             const times = hiddenVal.value.split(',').map(s => s.trim()).filter(s => s);
             const container = row.querySelector('.daily-times-container');
             times.forEach(t => {
                 const timeWrap = document.createElement('div');
                 timeWrap.className = 'flex items-center gap-1';
                 timeWrap.innerHTML = `
                     <input type='time' class='block rounded border-gray-300 shadow-sm focus:ring-emerald-500 focus:border-emerald-500 p-1 text-sm' value='${t}'>
                     <button type='button' class='remove-daily-time text-red-500 hover:text-red-700 font-bold px-1'>&times;</button>
                 `;
                 timeWrap.querySelector('.remove-daily-time').addEventListener('click', () => {
                     timeWrap.remove();
                 });
                 container.appendChild(timeWrap);
             });
          }
      }

      // Re-hydrate weekly/monthly values if they exist
      const weeklyVal = row.querySelector('.weekly-value');
      if (weeklyVal && weeklyVal.value) {
          const parts = weeklyVal.value.split('@');
          if (parts.length === 2) {
             const selectEl = row.querySelector('.weekly-day');
             const timeEl = row.querySelector('.weekly-time');
             if (selectEl) selectEl.value = parts[0];
             if (timeEl) timeEl.value = parts[1];
          }
      }

      const monthlyVal = row.querySelector('.monthly-value');
      if (monthlyVal && monthlyVal.value) {
          const parts = monthlyVal.value.split('@');
          if (parts.length === 2) {
             const dayEl = row.querySelector('.monthly-day');
             const timeEl = row.querySelector('.monthly-time');
             if (dayEl) dayEl.value = parts[0];
             if (timeEl) timeEl.value = parts[1];
          }
      }

      // Re-hydrate working hours if they exist
      const days = [
        { key: "Monday", cls: ".wh-mon" },
        { key: "Tuesday", cls: ".wh-tue" },
        { key: "Wednesday", cls: ".wh-wed" },
        { key: "Thursday", cls: ".wh-thu" },
        { key: "Friday", cls: ".wh-fri" },
        { key: "Saturday", cls: ".wh-sat" },
        { key: "Sunday", cls: ".wh-sun" }
      ];
      for (const day of days) {
          const hiddenInput = row.querySelector(day.cls);
          if (hiddenInput && hiddenInput.value) {
              const parts = hiddenInput.value.split('-');
              if (parts.length === 2) {
                  const startInput = row.querySelector(day.cls + "-start");
                  const endInput = row.querySelector(day.cls + "-end");
                  if (startInput) startInput.value = parts[0];
                  if (endInput) endInput.value = parts[1];
              }
          }
      }

      updateVisibility(row);
    }
  }


  // Multi-step form logic

  function renderActionEditor(action, actionContainer, appIdBase) {
      actionContainer.innerHTML = '';
      const actionType = action ? action.type : "shell_command";

      const typeSelect = document.createElement("select");
      typeSelect.className = "action-type-select mb-3 block w-full rounded border border-gray-300 px-3 py-2 text-sm";
      typeSelect.innerHTML = `
          <option value="shell_command" ${actionType === 'shell_command' ? 'selected' : ''}>Shell Command</option>
          <option value="external_app" ${actionType === 'external_app' ? 'selected' : ''}>External Application</option>
      `;
      actionContainer.appendChild(typeSelect);

      const contentDiv = document.createElement("div");
      contentDiv.className = "action-content";
      actionContainer.appendChild(contentDiv);

      function updateContent() {
          const type = typeSelect.value;
          if (type === "shell_command") {
              const cmd = (action && action.type === "shell_command") ? action.command : "";
              const c_err = (action && action.type === "shell_command") ? action.continue_on_error : false;
              contentDiv.innerHTML = `
                  <div class="space-y-3">
                      <div>
                          <label class="block text-xs font-medium text-gray-700 mb-1">Command</label>
                          <input type="text" class="action-cmd block w-full rounded border border-gray-300 px-3 py-2 text-sm" value="${cmd.replace(/"/g, '&quot;')}" placeholder="echo hello">
                      </div>
                      <div>
                          <label class="block text-xs font-medium text-gray-700 mb-1">Continue on Error</label>
                          <select class="action-cerr block w-full rounded border border-gray-300 px-3 py-2 text-sm">
                              <option value="false" ${!c_err ? 'selected' : ''}>No</option>
                              <option value="true" ${c_err ? 'selected' : ''}>Yes</option>
                          </select>
                      </div>
                  </div>
              `;
          } else {
              const appId = (action && action.type === "external_app") ? action.app_id : "";
              const appArgs = (action && action.type === "external_app") ? action.args : {};
              const argsJson = JSON.stringify(appArgs).replace(/"/g, '&quot;');
              const periodMode = (action && action.type === "external_app" && action.period_mode) ? action.period_mode : "custom";
              const startDate = normalizeDateExpression(action && action.type === "external_app" ? action.start_date : "");
              const endDate = normalizeDateExpression(action && action.type === "external_app" ? action.end_date : "");

              contentDiv.innerHTML = `
                  <div class="space-y-3">
                      <div class="app-select-container mb-4"></div>
                      <div class="app-periodization-container hidden p-3 bg-gray-50 border border-gray-200 rounded space-y-3" style="display:none">
                          <h4 class="text-xs font-semibold text-gray-800">Periodization & Dates</h4>
                          <div class="grid md:grid-cols-3 gap-3">
                              <div>
                                  <label class="block text-xs font-medium text-gray-700 mb-1">Period Mode</label>
                                  <select class="app-period-mode block w-full rounded border border-gray-300 px-2 py-1 text-sm bg-white">
                                      <option value="custom" ${periodMode === 'custom' ? 'selected' : ''}>Normal / Custom</option>
                                      <option value="daily" ${periodMode === 'daily' ? 'selected' : ''}>Daily</option>
                                      <option value="monthly" ${periodMode === 'monthly' ? 'selected' : ''}>Monthly</option>
                                      <option value="quarterly" ${periodMode === 'quarterly' ? 'selected' : ''}>Quarterly</option>
                                      <option value="a_month" ${periodMode === 'a_month' ? 'selected' : ''}>A Month</option>
                                      <option value="a_quarter" ${periodMode === 'a_quarter' ? 'selected' : ''}>A Quarter</option>
                                  </select>
                              </div>
                              <div>
                                  <label class="block text-xs font-medium text-gray-700 mb-1">Start Date</label>
                                  <div class="flex gap-1 mb-1">
                                      <select class="app-start-date-mode text-xs rounded border border-gray-300 px-1 py-1 bg-white">
                                          <option value="dynamic" ${!isFixedDate(startDate) ? 'selected' : ''}>Dynamic Expression</option>
                                          <option value="fixed" ${isFixedDate(startDate) ? 'selected' : ''}>Fixed Date</option>
                                      </select>
                                  </div>
                                  <input type="date" class="app-start-date-fixed block w-full rounded border border-gray-300 px-2 py-1 text-sm ${!isFixedDate(startDate) ? 'hidden' : ''}" value="${isFixedDate(startDate) ? startDate : ''}">
                                  <select class="app-start-date-dyn block w-full rounded border border-gray-300 px-2 py-1 text-sm bg-white ${isFixedDate(startDate) ? 'hidden' : ''}">
                                      <option value="today" ${startDate === 'today' || !startDate ? 'selected' : ''}>Today</option>
                                      <option value="yesterday" ${startDate === 'yesterday' ? 'selected' : ''}>Yesterday</option>
                                      <option value="tomorrow" ${startDate === 'tomorrow' ? 'selected' : ''}>Tomorrow</option>
                                      <option value="beginning_of_month" ${startDate === 'beginning_of_month' ? 'selected' : ''}>Beginning of Month</option>
                                      <option value="beginning_of_prev_month" ${startDate === 'beginning_of_prev_month' ? 'selected' : ''}>Beginning of Previous Month</option>
                                      <option value="eomonth" ${startDate === 'eomonth' ? 'selected' : ''}>End of Month</option>
                                      <optgroup label="Next Weekday">
                                          <option value="next mon" ${startDate === 'next mon' ? 'selected' : ''}>Next Monday</option>
                                          <option value="next tue" ${startDate === 'next tue' ? 'selected' : ''}>Next Tuesday</option>
                                          <option value="next wed" ${startDate === 'next wed' ? 'selected' : ''}>Next Wednesday</option>
                                          <option value="next thu" ${startDate === 'next thu' ? 'selected' : ''}>Next Thursday</option>
                                          <option value="next fri" ${startDate === 'next fri' ? 'selected' : ''}>Next Friday</option>
                                          <option value="next sat" ${startDate === 'next sat' ? 'selected' : ''}>Next Saturday</option>
                                          <option value="next sun" ${startDate === 'next sun' ? 'selected' : ''}>Next Sunday</option>
                                      </optgroup>
                                  </select>
                              </div>
                              <div>
                                  <label class="block text-xs font-medium text-gray-700 mb-1">Target Arg for Start Date</label>
                                  <select class="app-start-date-arg block w-full rounded border border-gray-300 px-2 py-1 text-sm bg-white"><option value="">-- Hardcoded / None --</option></select>
                              </div>
                              <div>
                                  <label class="block text-xs font-medium text-gray-700 mb-1">End Date</label>
                                  <div class="flex gap-1 mb-1">
                                      <select class="app-end-date-mode text-xs rounded border border-gray-300 px-1 py-1 bg-white">
                                          <option value="dynamic" ${!isFixedDate(endDate) ? 'selected' : ''}>Dynamic Expression</option>
                                          <option value="fixed" ${isFixedDate(endDate) ? 'selected' : ''}>Fixed Date</option>
                                      </select>
                                  </div>
                                  <input type="date" class="app-end-date-fixed block w-full rounded border border-gray-300 px-2 py-1 text-sm ${!isFixedDate(endDate) ? 'hidden' : ''}" value="${isFixedDate(endDate) ? endDate : ''}">
                                  <select class="app-end-date-dyn block w-full rounded border border-gray-300 px-2 py-1 text-sm bg-white ${isFixedDate(endDate) ? 'hidden' : ''}">
                                      <option value="today" ${endDate === 'today' ? 'selected' : ''}>Today</option>
                                      <option value="yesterday" ${endDate === 'yesterday' ? 'selected' : ''}>Yesterday</option>
                                      <option value="tomorrow" ${endDate === 'tomorrow' ? 'selected' : ''}>Tomorrow</option>
                                      <option value="beginning_of_month" ${endDate === 'beginning_of_month' ? 'selected' : ''}>Beginning of Month</option>
                                      <option value="beginning_of_prev_month" ${endDate === 'beginning_of_prev_month' ? 'selected' : ''}>Beginning of Previous Month</option>
                                      <option value="eomonth" ${endDate === 'eomonth' || !endDate ? 'selected' : ''}>End of Month</option>
                                      <option value="next week" ${endDate === 'next week' ? 'selected' : ''}>Next Week (7 days from Start Date)</option>
                                      <optgroup label="Next Weekday">
                                          <option value="next mon" ${endDate === 'next mon' ? 'selected' : ''}>Next Monday</option>
                                          <option value="next tue" ${endDate === 'next tue' ? 'selected' : ''}>Next Tuesday</option>
                                          <option value="next wed" ${endDate === 'next wed' ? 'selected' : ''}>Next Wednesday</option>
                                          <option value="next thu" ${endDate === 'next thu' ? 'selected' : ''}>Next Thursday</option>
                                          <option value="next fri" ${endDate === 'next fri' ? 'selected' : ''}>Next Friday</option>
                                          <option value="next sat" ${endDate === 'next sat' ? 'selected' : ''}>Next Saturday</option>
                                          <option value="next sun" ${endDate === 'next sun' ? 'selected' : ''}>Next Sunday</option>
                                      </optgroup>
                                  </select>
                              </div>
                              <div>
                                  <label class="block text-xs font-medium text-gray-700 mb-1">Target Arg for End Date</label>
                                  <select class="app-end-date-arg block w-full rounded border border-gray-300 px-2 py-1 text-sm bg-white"><option value="">-- Hardcoded / None --</option></select>
                              </div>
                          </div>
                      </div>
                      <div class="app-preview-box hidden p-3 bg-emerald-50 border border-emerald-200 rounded text-xs text-emerald-900" style="display:none">
                          <h5 class="font-bold text-emerald-800 mb-1">Live Execution Preview (Next 10 Executions)</h5>
                          <div class="app-preview-contents font-mono space-y-1 text-emerald-950">Calculating preview...</div>
                      </div>
                      <div class="app-dynamic-inputs space-y-3"></div>
                      <input type="hidden" class="app-args-hidden" value="${argsJson}">
                      <input type="hidden" class="app-id-hidden" value="${appId}">
                  </div>
              `;

              const sdModeSel = contentDiv.querySelector(".app-start-date-mode");
              const sdFixedInp = contentDiv.querySelector(".app-start-date-fixed");
              const sdDynSel = contentDiv.querySelector(".app-start-date-dyn");

              const edModeSel = contentDiv.querySelector(".app-end-date-mode");
              const edFixedInp = contentDiv.querySelector(".app-end-date-fixed");
              const edDynSel = contentDiv.querySelector(".app-end-date-dyn");
              const sdArgSel = contentDiv.querySelector(".app-start-date-arg");
              const edArgSel = contentDiv.querySelector(".app-end-date-arg");
              if (sdArgSel) sdArgSel.dataset.selectedArg = action && action.type === "external_app" ? (action.start_date_arg || "") : "";
              if (edArgSel) edArgSel.dataset.selectedArg = action && action.type === "external_app" ? (action.end_date_arg || "") : "";

              if (sdModeSel) {
                  sdModeSel.addEventListener("change", () => {
                      if (sdModeSel.value === "fixed") {
                          sdFixedInp.classList.remove("hidden");
                          sdDynSel.classList.add("hidden");
                      } else {
                          sdFixedInp.classList.add("hidden");
                          sdDynSel.classList.remove("hidden");
                      }
                      updateAppPreview(contentDiv);
                  });
              }

              if (edModeSel) {
                  edModeSel.addEventListener("change", () => {
                      if (edModeSel.value === "fixed") {
                          edFixedInp.classList.remove("hidden");
                          edDynSel.classList.add("hidden");
                      } else {
                          edFixedInp.classList.add("hidden");
                          edDynSel.classList.remove("hidden");
                      }
                      updateAppPreview(contentDiv);
                  });
              }

              contentDiv.querySelectorAll("select, input").forEach(el => {
                  el.addEventListener("change", () => updateAppPreview(contentDiv));
                  el.addEventListener("input", () => updateAppPreview(contentDiv));
              });

              setTimeout(() => updateAppPreview(contentDiv), 100);

              const selContainer = contentDiv.querySelector(".app-select-container");
              const dynContainer = contentDiv.querySelector(".app-dynamic-inputs");
              const idHidden = contentDiv.querySelector(".app-id-hidden");
              const argsHidden = contentDiv.querySelector(".app-args-hidden");

              if (window.api.getRegisteredAppsCache() === null || window.api.getRegisteredAppsCache() === undefined) {
                  loadRegisteredAppsForContainer(selContainer, dynContainer, idHidden, argsHidden, appIdBase);
              } else {
                  renderAppList(window.api.getRegisteredAppsCache(), selContainer, dynContainer, idHidden, argsHidden, appIdBase);
              }
          }
      }

      typeSelect.setAttribute("@change", "window.updateRunnerActionContent($el)");
      typeSelect.__updateContent = updateContent;
      window.updateRunnerActionContent = function (element) {
          if (element && typeof element.__updateContent === "function") element.__updateContent();
      };
      updateContent();
  }

  function addStepBlock(container, step, index, isPostRun) {
      const stepDiv = document.createElement("div");
      stepDiv.className = "step-block p-4 border border-gray-300 bg-white rounded shadow-sm relative";

      const stepName = step ? (step.name || "") : (isPostRun ? "Post Run Step" : "Step");
      const stepMode = step ? step.mode : "sequential";
      const actions = step ? (step.actions || []) : [];

      stepDiv.innerHTML = `
          <button type="button" @click="$el.closest('.step-block').remove()" class="remove-step absolute top-2 right-2 text-red-500 hover:text-red-700 font-bold px-2 py-1 bg-red-50 rounded">X</button>
          <div class="mb-4">
              <label class="block text-xs font-medium text-gray-700 mb-1">Step Name (Optional)</label>
              <input type="text" class="step-name block w-full rounded border border-gray-300 px-3 py-2 text-sm" value="${stepName.replace(/"/g, '&quot;')}" placeholder="My Step">
          </div>
          <div class="mb-4">
              <label class="block text-xs font-medium text-gray-700 mb-1">Execution Mode</label>
              <select class="step-mode block w-full rounded border border-gray-300 px-3 py-2 text-sm">
                  <option value="sequential" ${stepMode === 'sequential' ? 'selected' : ''}>Sequential</option>
                  <option value="parallel" ${stepMode === 'parallel' ? 'selected' : ''}>Parallel</option>
              </select>
          </div>

          <div class="actions-container space-y-4"></div>
          <button type="button" @click="window.addRunnerAction($el)" class="add-action-btn mt-3 rounded border border-gray-300 bg-gray-100 text-gray-800 px-3 py-1 text-xs font-semibold hover:bg-gray-200">+ Add Action</button>
      `;

      container.appendChild(stepDiv);

      const actionsContainer = stepDiv.querySelector(".actions-container");

      function renderAction(act) {
          const actionDiv = document.createElement("div");
          actionDiv.className = "action-block p-3 border border-purple-200 bg-purple-50 rounded relative";
          actionDiv.innerHTML = `<button type="button" @click="$el.closest('.action-block').remove()" class="remove-action absolute top-2 right-2 text-red-500 hover:text-red-700 font-bold px-2 py-1 text-xs rounded">X</button><div class="action-editor"></div>`;
          actionsContainer.appendChild(actionDiv);

          const editorDiv = actionDiv.querySelector(".action-editor");
          const appIdBase = "app-" + Date.now() + Math.random().toString(36).substr(2, 5);
          renderActionEditor(act, editorDiv, appIdBase);
      }

      stepDiv.__renderAction = renderAction;
      window.addRunnerAction = function (button) {
          const step = button.closest(".step-block");
          if (step && typeof step.__renderAction === "function") step.__renderAction(null);
      };

      if (actions.length === 0) {
          renderAction(null);
      } else {
          actions.forEach(a => renderAction(a));
      }

  }

  function initSteps(containerId, hiddenId, isPostRun) {
      const container = document.getElementById(containerId);
      const hidden = document.getElementById(hiddenId);

      if (!container || !hidden) return;

      let initialData = [];
      try {
          initialData = JSON.parse(hidden.value || "[]");
      } catch (e) {
          console.error("Failed to parse steps JSON", e);
      }

      initialData.forEach((s, i) => addStepBlock(container, s, i, isPostRun));

      window.addRunnerStep = function (targetId, postRun) {
          const target = document.getElementById(targetId);
          if (target) addStepBlock(target, null, target.children.length, postRun);
      };
  }

  function serializeSteps(containerId) {
      const container = document.getElementById(containerId);
      if (!container) return [];

      const steps = [];
      const stepBlocks = container.querySelectorAll(".step-block");

      stepBlocks.forEach(stepBlock => {
          const stepName = stepBlock.querySelector(".step-name").value.trim();
          const stepMode = stepBlock.querySelector(".step-mode").value;

          const actions = [];
          const actionBlocks = stepBlock.querySelectorAll(".action-block");

          actionBlocks.forEach(actionBlock => {
              const type = actionBlock.querySelector(".action-type-select").value;
              if (type === "shell_command") {
                  const cmd = actionBlock.querySelector(".action-cmd").value.trim();
                  const cerr = actionBlock.querySelector(".action-cerr").value === "true";
                  if (cmd) {
                      actions.push({
                          type: "shell_command",
                          command: cmd,
                          continue_on_error: cerr
                      });
                  }
              } else if (type === "external_app") {
                  const dynContainer = actionBlock.querySelector(".app-dynamic-inputs");
                  const argsHidden = actionBlock.querySelector(".app-args-hidden");

                  if (window.validation.serializeExternalApp(dynContainer, argsHidden)) {
                      const appId = actionBlock.querySelector(".app-id-hidden").value;
                      let args = {};
                      try { args = JSON.parse(argsHidden.value); } catch(e){}

                      const periodModeEl = actionBlock.querySelector(".app-period-mode");
                      const periodModeVal = periodModeEl ? periodModeEl.value : "custom";

                      const sdModeEl = actionBlock.querySelector(".app-start-date-mode");
                      const sdFixedEl = actionBlock.querySelector(".app-start-date-fixed");
                      const sdDynEl = actionBlock.querySelector(".app-start-date-dyn");
                      const periodization = actionBlock.querySelector(".app-periodization-container");
                      const periodizationVisible = periodization &&
                          !periodization.classList.contains("hidden") &&
                          periodization.style.display !== "none";
                      let startDateVal = "";
                      if (periodizationVisible && sdModeEl) {
                          startDateVal = sdModeEl.value === "fixed" ? (sdFixedEl ? sdFixedEl.value : "") : (sdDynEl ? sdDynEl.value : "");
                      }

                      const edModeEl = actionBlock.querySelector(".app-end-date-mode");
                      const edFixedEl = actionBlock.querySelector(".app-end-date-fixed");
                      const edDynEl = actionBlock.querySelector(".app-end-date-dyn");
                      let endDateVal = "";
                      if (periodizationVisible && edModeEl) {
                          endDateVal = edModeEl.value === "fixed" ? (edFixedEl ? edFixedEl.value : "") : (edDynEl ? edDynEl.value : "");
                      }

                      if (appId) {
                          actions.push({
                              type: "external_app",
                              app_id: appId,
                              args: args,
                              period_mode: periodModeVal,
                              start_date: startDateVal ? startDateVal : null,
                              end_date: endDateVal ? endDateVal : null,
                              start_date_arg: actionBlock.querySelector(".app-start-date-arg")?.value || null,
                              end_date_arg: actionBlock.querySelector(".app-end-date-arg")?.value || null
                          });
                      }
                  } else {
                     throw new Error("Validation failed for external app");
                  }
              }
          });

          steps.push({
              name: stepName ? stepName : null,
              mode: stepMode,
              actions: actions
          });
      });
      return steps;
  }


  function loadRegisteredAppsForContainer(selectContainer, dynamicInputs, idHidden, argsHidden, idPrefix) {
      window.api
        .fetchApps()
        .then((apps) => {
          window.api.setRegisteredAppsCache(apps);
          renderAppList(apps, selectContainer, dynamicInputs, idHidden, argsHidden, idPrefix);
        })
        .catch((err) => {
          console.error("Failed to load apps", err);
          selectContainer.innerHTML =
            '<span class="text-sm text-red-500">Failed to load registered applications.</span>';
        });
  }

  function renderAppList(apps, selectContainer, dynamicInputs, idHidden, argsHidden, idPrefix) {
    if (apps.length === 0) {
      selectContainer.innerHTML =
        '<span class="text-sm text-gray-500">No applications registered. Register one in the Apps section.</span>';
      return;
    }

    let options = "<option value=''>-- Select Application --</option>";
    const selectedId = idHidden ? idHidden.value : null;
    apps.forEach((app) => {
      const selected = app.id === selectedId ? "selected" : "";
      options += `<option value="${app.id}" ${selected}>${app.name} (${app.id})</option>`;
    });

    selectContainer.innerHTML = `
          <label class="block mb-2">
              <span class="text-sm font-semibold text-gray-700">Application</span>
              <select class="mt-1 block w-full rounded border border-gray-300 px-3 py-2 text-sm bg-white" id="${idPrefix}-select">
                  ${options}
              </select>
          </label>
      `;

    const selectEl = document.getElementById(`${idPrefix}-select`);
    selectEl.addEventListener("change", function () {
      if (idHidden) {
          idHidden.value = this.value;
      }
      if (this.value) {
        if (argsHidden) argsHidden.value = "{}"; // Reset args when app changes
        loadAppManifest(this.value, dynamicInputs, argsHidden, idPrefix);
      } else {
        if (dynamicInputs) dynamicInputs.innerHTML = "";
        if (argsHidden) argsHidden.value = "{}";
      }
    });

    if (selectedId) {
      // Use requestAnimationFrame to ensure the modal/DOM updates are processed
      // before attempting to render dynamic inputs.
      requestAnimationFrame(() => {
          loadAppManifest(selectedId, dynamicInputs, argsHidden, idPrefix);
      });
    }
  }

  async function loadAppManifest(appId, dynamicInputs, argsHidden, idPrefix) {
    if (!dynamicInputs) return;
    dynamicInputs.dataset.manifestLoaded = "false";
    dynamicInputs.innerHTML =
      '<div class="text-sm text-gray-500">Loading manifest...</div>';
    const loadingAction = dynamicInputs.closest(".action-editor");
    for (const selector of [".app-periodization-container", ".app-preview-box"]) {
      const element = loadingAction?.querySelector(selector);
      if (element) {
        element.classList.add("hidden");
        element.style.display = "none";
      }
    }
    try {
      const manifest = await window.api.fetchAppManifest(appId);
      if (!manifest || !manifest.arguments || manifest.arguments.length === 0) {
        dynamicInputs.innerHTML =
          '<span class="text-sm text-gray-500">No configurable arguments.</span>';
        dynamicInputs.dataset.manifestLoaded = "true";
        const contentDiv = dynamicInputs.closest(".action-editor");
        contentDiv?.querySelector(".app-periodization-container")?.classList.add("hidden");
        contentDiv?.querySelector(".app-preview-box")?.classList.add("hidden");
        if (contentDiv?.querySelector(".app-periodization-container")) {
          contentDiv.querySelector(".app-periodization-container").style.display = "none";
        }
        if (contentDiv?.querySelector(".app-preview-box")) {
          contentDiv.querySelector(".app-preview-box").style.display = "none";
        }
        return;
      }

      let currentArgs = {};
      try {
        if (argsHidden && argsHidden.value) {
            currentArgs = JSON.parse(argsHidden.value || "{}");
        }
      } catch (e) {
        console.error("Failed to parse existing args", e);
      }

      const contentDiv = dynamicInputs.closest(".action-editor");
      const updatePeriodizationVisibility = () => {
          const hasDateArgs = Array.from(dynamicInputs.querySelectorAll(".arg-container")).some(container => {
              if (container.dataset.dependenciesSatisfied === "false") return false;
              const isMapped = container.dataset.mappedDateArg === "true";
              if (!isMapped && (container.style.display === "none" || container.classList.contains("hidden"))) {
                  return false;
              }
              const input = container.querySelector("[data-arg-name]");
              const name = input?.dataset.argName?.toLowerCase() || "";
              return name.includes("date") || name.includes("period") ||
                  input?.dataset.argType === "date_var";
          });
          if (!contentDiv) return;
          const appPreviewBox = contentDiv.querySelector(".app-preview-box");
          const periodizationContainer = contentDiv.querySelector(".app-periodization-container");
          if (periodizationContainer) {
              periodizationContainer.classList.toggle("hidden", !hasDateArgs);
              periodizationContainer.style.display = hasDateArgs ? "" : "none";
          }
          if (appPreviewBox) {
              appPreviewBox.classList.toggle("hidden", !hasDateArgs);
              appPreviewBox.style.display = hasDateArgs ? "" : "none";
          }
      };

      let html =
        '<h4 class="text-sm font-semibold text-gray-800 border-b border-gray-200 pb-1 mb-3">Arguments</h4>';

      manifest.arguments.forEach((arg) => {
        const val =
          currentArgs[arg.name] !== undefined
            ? currentArgs[arg.name]
            : arg.default_value;
        const requiredAsterisk = arg.required
          ? '<span class="text-red-500">*</span>'
          : "";
        const id = `${idPrefix}-arg-${arg.name}`;

        let dependsData = "";
        if (arg.depends_on) {
          dependsData = ` data-depends='${JSON.stringify(arg.depends_on).replace(/'/g, "&#39;")}'`;
        }

        if (arg.arg_type === "boolean") {
          const checked = val === "true" || val === true ? "checked" : "";
          html += `
            <div class="mb-3 arg-container" ${dependsData}>
                <label class="flex items-center gap-2 text-sm text-gray-700">
                    <input type="checkbox" id="${id}" data-arg-name="${arg.name}" data-arg-type="boolean" ${checked} class="rounded border-gray-300 text-emerald-600 focus:ring-emerald-500">
                    <span class="font-semibold">${arg.name}</span> ${requiredAsterisk}
                </label>
                ${arg.description ? `<p class="text-xs text-gray-500 mt-1 ml-6">${arg.description}</p>` : ""}
            </div>
          `;
        } else if (arg.arg_type === "list" || (arg.arg_type === "string" && arg.options && arg.options.length > 0)) {
          let opts = '<option value="">-- Select --</option>';
          (Array.isArray(arg.options) ? arg.options : []).forEach((opt) => {
            const selected = opt === val ? "selected" : "";
            opts += `<option value="${opt}" ${selected}>${opt}</option>`;
          });
          html += `
            <div class="mb-3 arg-container" ${dependsData}>
                <label class="block text-sm font-semibold text-gray-700 mb-1">${arg.name} ${requiredAsterisk}</label>
                <select id="${id}" data-arg-name="${arg.name}" class="block w-full rounded border border-gray-300 px-3 py-2 text-sm">
                    ${opts}
                </select>
                ${arg.description ? `<p class="text-xs text-gray-500 mt-1">${arg.description}</p>` : ""}
            </div>
          `;
        } else if (arg.arg_type === "date_var") {
             const dateVars = ["today", "yesterday", "tomorrow", "beginning_of_month", "eomonth", "next mon", "next tue", "next wed", "next thu", "next fri", "next sat", "next sun"];
             let isVar = dateVars.includes(val);
             let dateVal = isVar ? "" : val;
             let varVal = isVar ? val : "today";

             html += `
               <div class="mb-3 arg-container" ${dependsData}>
                   <label class="block text-sm font-semibold text-gray-700 mb-1">${arg.name} ${requiredAsterisk}</label>
                   <div class="flex gap-2 mb-1">
                       <label class="text-xs flex items-center gap-1"><input type="radio" name="mode_${id}" value="fixed" ${!isVar ? 'checked' : ''} onchange="document.getElementById('fixed_${id}').style.display='block'; document.getElementById('var_${id}').style.display='none';"> Fixed Date</label>
                       <label class="text-xs flex items-center gap-1"><input type="radio" name="mode_${id}" value="var" ${isVar ? 'checked' : ''} onchange="document.getElementById('fixed_${id}').style.display='none'; document.getElementById('var_${id}').style.display='block';"> Dynamic</label>
                   </div>
                   <input type="date" id="fixed_${id}" data-arg-name="${arg.name}" data-arg-type="date_var" data-group="datevar" class="block w-full rounded border border-gray-300 px-3 py-2 text-sm" value="${dateVal}" style="display: ${!isVar ? 'block' : 'none'}">
                   <select id="var_${id}" data-arg-name="${arg.name}" data-arg-type="date_var" data-group="datevar" class="block w-full rounded border border-gray-300 px-3 py-2 text-sm" style="display: ${isVar ? 'block' : 'none'}">
                                            <option value="today" ${varVal === 'today' ? 'selected' : ''}>Today</option>
                      <option value="yesterday" ${varVal === 'yesterday' ? 'selected' : ''}>Yesterday</option>
                      <option value="tomorrow" ${varVal === 'tomorrow' ? 'selected' : ''}>Tomorrow</option>
                      <option value="beginning_of_month" ${varVal === 'beginning_of_month' ? 'selected' : ''}>Beginning of Month</option>
                      <option value="eomonth" ${varVal === 'eomonth' ? 'selected' : ''}>End of Month</option>
                      <optgroup label="Next">
                        <option value="next mon" ${varVal === 'next mon' ? 'selected' : ''}>Monday</option>
                        <option value="next tue" ${varVal === 'next tue' ? 'selected' : ''}>Tuesday</option>
                        <option value="next wed" ${varVal === 'next wed' ? 'selected' : ''}>Wednesday</option>
                        <option value="next thu" ${varVal === 'next thu' ? 'selected' : ''}>Thursday</option>
                        <option value="next fri" ${varVal === 'next fri' ? 'selected' : ''}>Friday</option>
                        <option value="next sat" ${varVal === 'next sat' ? 'selected' : ''}>Saturday</option>
                        <option value="next sun" ${varVal === 'next sun' ? 'selected' : ''}>Sunday</option>
                      </optgroup>
                   </select>
                   ${arg.description ? `<p class="text-xs text-gray-500 mt-1">${arg.description}</p>` : ""}
               </div>
             `;
        } else if (arg.arg_type === "multi_list" && arg.options && arg.options.length > 0) {
            let currentList = [];
            if (Array.isArray(val)) {
                currentList = val;
            } else if (val) {
                try {
                    const parsed = JSON.parse(val);
                    currentList = Array.isArray(parsed)
                        ? parsed
                        : val.split(",").map((item) => item.trim());
                } catch {
                    currentList = val.split(",").map((item) => item.trim());
                }
            }
            let checkBoxes = "";
            arg.options.forEach((opt, idx) => {
               const checked = currentList.includes(opt) ? "checked" : "";
               checkBoxes += `
                 <label class="flex items-center gap-2 text-sm text-gray-700 py-1">
                     <input type="checkbox" data-arg-name="${arg.name}" data-arg-type="multi_list" data-multilist="${arg.name}" value="${opt}" ${checked} class="rounded border-gray-300 text-emerald-600 focus:ring-emerald-500">
                     <span>${opt}</span>
                 </label>
               `;
            });

            html += `
              <div class="mb-3 arg-container" ${dependsData}>
                  <label class="block text-sm font-semibold text-gray-700 mb-1">${arg.name} ${requiredAsterisk}</label>
                  <div class="flex items-center gap-2 mb-2">
                      <button type="button" data-multilist-action="select-all" data-multilist-name="${arg.name}" class="text-xs text-emerald-700 hover:text-emerald-900 font-medium">Select All</button>
                      <button type="button" data-multilist-action="clear-all" data-multilist-name="${arg.name}" class="text-xs text-gray-600 hover:text-gray-900 font-medium">Clear All</button>
                  </div>
                  <div class="max-h-48 overflow-y-auto border border-gray-300 rounded p-2 bg-white" data-group="multilist" id="${id}">
                      ${checkBoxes}
                  </div>
                  ${arg.description ? `<p class="text-xs text-gray-500 mt-1">${arg.description}</p>` : ""}
              </div>
            `;

        } else if (arg.arg_type === "number") {
          html += `
            <div class="mb-3 arg-container" ${dependsData}>
                <label class="block text-sm font-semibold text-gray-700 mb-1">${arg.name} ${requiredAsterisk}</label>
                <input type="number" id="${id}" data-arg-name="${arg.name}" class="block w-full rounded border border-gray-300 px-3 py-2 text-sm" value="${val || ""}">
                ${arg.description ? `<p class="text-xs text-gray-500 mt-1">${arg.description}</p>` : ""}
            </div>
          `;
        } else {
          html += `
            <div class="mb-3 arg-container" ${dependsData}>
                <label class="block text-sm font-semibold text-gray-700 mb-1">${arg.name} ${requiredAsterisk}</label>
                <input type="text" id="${id}" data-arg-name="${arg.name}" class="block w-full rounded border border-gray-300 px-3 py-2 text-sm" value="${(val || "").replace(/"/g, '&quot;')}">
                ${arg.description ? `<p class="text-xs text-gray-500 mt-1">${arg.description}</p>` : ""}
            </div>
          `;
        }
      });

      dynamicInputs.innerHTML = html;
      dynamicInputs.dataset.manifestLoaded = "true";

      const actionContent = dynamicInputs.closest(".action-editor");
      const startArgSelect = actionContent && actionContent.querySelector(".app-start-date-arg");
      const endArgSelect = actionContent && actionContent.querySelector(".app-end-date-arg");
      const normalizeArgName = (name) => (name || "").toLowerCase().replace(/^--+/, "").replace(/_/g, "-");
      const populateDateArgSelect = (select, preferredName, expectedName) => {
        if (!select) return;
        select.replaceChildren(new Option("-- Hardcoded / None --", ""));
        manifest.arguments.forEach((arg) => {
          const option = new Option(arg.name, arg.name);
          select.add(option);
        });
        const autoMatch = manifest.arguments.find((arg) => normalizeArgName(arg.name) === expectedName);
        const requestedName = preferredName || (autoMatch ? autoMatch.name : "");
        select.value = manifest.arguments.some((arg) => arg.name === requestedName) ? requestedName : "";
      };
      populateDateArgSelect(startArgSelect, startArgSelect && startArgSelect.dataset.selectedArg, "start-date");
      populateDateArgSelect(endArgSelect, endArgSelect && endArgSelect.dataset.selectedArg, "end-date");
      if (startArgSelect && endArgSelect && startArgSelect.value && startArgSelect.value === endArgSelect.value) {
        endArgSelect.value = "";
      }

      const updateMappedDateArguments = () => {
        const mappedNames = new Set(
          [startArgSelect && startArgSelect.value, endArgSelect && endArgSelect.value].filter(Boolean),
        );
        dynamicInputs.querySelectorAll(".arg-container").forEach((container) => {
          const argInput = container.querySelector("[data-arg-name]");
          const isMapped = Boolean(argInput && mappedNames.has(argInput.dataset.argName));
          container.classList.toggle("hidden", isMapped);
          container.dataset.mappedDateArg = isMapped ? "true" : "false";
          container.style.display = isMapped ? "none" : "";
        });
        if (startArgSelect && endArgSelect) {
          Array.from(startArgSelect.options).forEach((option) => {
            if (option.value) option.disabled = option.value === endArgSelect.value;
          });
          Array.from(endArgSelect.options).forEach((option) => {
            if (option.value) option.disabled = option.value === startArgSelect.value;
          });
          startArgSelect.options[0].disabled = false;
          endArgSelect.options[0].disabled = false;
        }
        updatePeriodizationVisibility();
      };
      if (startArgSelect) startArgSelect.addEventListener("change", () => {
        updateMappedDateArguments();
        updateAppPreview(actionContent);
      });
      if (endArgSelect) endArgSelect.addEventListener("change", () => {
        updateMappedDateArguments();
        updateAppPreview(actionContent);
      });
      updateMappedDateArguments();
      if (actionContent) {
        dynamicInputs.onchange = () => updateAppPreview(actionContent);
        dynamicInputs.oninput = () => updateAppPreview(actionContent);
        updateAppPreview(actionContent);
      }

      function evaluateDependencies() {
        const containers = dynamicInputs.querySelectorAll(".arg-container[data-depends]");
        containers.forEach(container => {
           const dependsJson = container.getAttribute("data-depends");
           if (!dependsJson) return;

           let dependsMap;
           try {
               dependsMap = JSON.parse(dependsJson);
           } catch(e) {
               return;
           }

           let allMet = true;
           for (const [depName, allowedValues] of Object.entries(dependsMap)) {
               const dependencyInputs = Array.from(
                   dynamicInputs.querySelectorAll("[data-arg-name]"),
               ).filter(input => input.dataset.argName === depName);
               if (dependencyInputs.length > 0) {
                   let currentValues;
                   if (dependencyInputs.some(input => input.hasAttribute("data-multilist"))) {
                       currentValues = dependencyInputs
                           .filter(input => input.hasAttribute("data-multilist") && input.checked)
                           .map(input => input.value);
                   } else {
                       const depInput = dependencyInputs[0];
                       if (depInput.type === "checkbox") {
                           currentValues = [depInput.checked ? "true" : "false"];
                       } else {
                           currentValues = [depInput.value];
                       }
                   }

                   if (
                       !Array.isArray(allowedValues) ||
                       !allowedValues.some(value => currentValues.includes(value))
                   ) {
                       allMet = false;
                       break;
                   }
               }
           }

           container.dataset.dependenciesSatisfied = allMet ? "true" : "false";
           if (allMet && container.dataset.mappedDateArg !== "true") {
               container.style.display = "block";
               container.classList.remove("hidden");
           } else {
               container.style.display = "none";
               container.classList.add("hidden");
           }
        });
        updatePeriodizationVisibility();
      }

      const inputs = dynamicInputs.querySelectorAll(
        "input[data-arg-name], select[data-arg-name], input[type='radio']",
      );
      inputs.forEach((input) => {
        input.addEventListener("change", evaluateDependencies);
        input.addEventListener("input", evaluateDependencies);
      });

      dynamicInputs.querySelectorAll("button[data-multilist-action]").forEach((button) => {
        button.addEventListener("click", () => {
          const listName = button.dataset.multilistName;
          const shouldSelect = button.dataset.multilistAction === "select-all";
          const checkboxes = Array.from(
            dynamicInputs.querySelectorAll("input[data-multilist]"),
          ).filter((input) => input.dataset.multilist === listName);
          checkboxes.forEach((checkbox) => {
            checkbox.checked = shouldSelect;
          });
          if (checkboxes.length > 0) {
            checkboxes[0].dispatchEvent(new Event("change", { bubbles: true }));
          }
        });
      });
      evaluateDependencies();
    } catch (e) {
      console.error("Failed to load app manifest", e);
      dynamicInputs.innerHTML =
        '<span class="text-sm text-red-500">Failed to load manifest. Ensure the app executable is correct.</span>';
      const contentDiv = dynamicInputs.closest(".action-editor");
      contentDiv?.querySelector(".app-periodization-container")?.classList.add("hidden");
      contentDiv?.querySelector(".app-preview-box")?.classList.add("hidden");
      if (contentDiv?.querySelector(".app-periodization-container")) {
        contentDiv.querySelector(".app-periodization-container").style.display = "none";
      }
      if (contentDiv?.querySelector(".app-preview-box")) {
        contentDiv.querySelector(".app-preview-box").style.display = "none";
      }
    }
  }


  initSteps("steps-container", "steps-hidden", false);
  initSteps("post-run-steps-container", "post-run-steps-hidden", true);

  // Live Execution Preview update logic
  let previewDebounceTimer = null;

  function updateLivePreview() {
    const previewContainer = document.getElementById("preview-contents");
    if (!previewContainer) return;

    if (schedulesHidden) schedulesHidden.value = buildSchedules();

    let stepsJson = "[]";
    let postRunStepsJson = "[]";
    try {
        stepsJson = JSON.stringify(serializeSteps("steps-container"));
    } catch(e) {}
    try {
        postRunStepsJson = JSON.stringify(serializeSteps("post-run-steps-container"));
    } catch(e) {}

    const formData = new URLSearchParams();
    const nameInput = document.querySelector("input[name='name']");
    const idInput = document.querySelector("input[name='id']");
    const pmSelect = document.querySelector("select[name='period_mode']");
    const sdInput = document.querySelector("input[name='start_date']");
    const edInput = document.querySelector("input[name='end_date']");
    const enabledCheck = document.querySelector("input[name='enabled']");
    const timeoutInput = document.querySelector("input[name='timeout_seconds']");

    if (nameInput) formData.append("name", nameInput.value);
    if (idInput) formData.append("id", idInput.value);
    if (pmSelect) formData.append("period_mode", pmSelect.value);
    if (sdInput) formData.append("start_date", sdInput.value);
    if (edInput) formData.append("end_date", edInput.value);
    if (enabledCheck && enabledCheck.checked) formData.append("enabled", "on");
    if (timeoutInput) formData.append("timeout_seconds", timeoutInput.value);
    if (schedulesHidden) formData.append("schedules", schedulesHidden.value);
    formData.append("steps", stepsJson);
    formData.append("post_run_steps", postRunStepsJson);

    fetch("/api/tasks/preview", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: formData.toString()
    })
    .then(res => res.json())
    .then(data => {
        if (!data.success) {
            previewContainer.innerHTML = `<span class='text-red-600 font-semibold'>${data.error || "Validation error"}</span>`;
            return;
        }

        if (!data.executions || data.executions.length === 0) {
            previewContainer.innerHTML = "<span class='text-gray-500 italic'>No upcoming executions</span>";
            return;
        }

        let html = "<ul class='list-disc list-inside space-y-1'>";
        data.executions.forEach((item, idx) => {
            html += `<li><span class='font-semibold text-emerald-900'>#${idx + 1}:</span> ${item.scheduled_at_formatted} <span class='text-gray-500'>(Period: ${item.period_start} &rarr; ${item.period_end})</span></li>`;
        });
        html += "</ul>";
        previewContainer.innerHTML = html;
    })
    .catch(err => {
        previewContainer.innerHTML = `<span class='text-amber-600'>Error loading preview: ${err.message}</span>`;
    });
  }

  function schedulePreviewUpdate() {
    if (previewDebounceTimer) clearTimeout(previewDebounceTimer);
    previewDebounceTimer = setTimeout(updateLivePreview, 300);
  }

  const form = document.querySelector("form");
  if (form) {
    window.schedulePreviewUpdate = schedulePreviewUpdate;
    window.runnerFormSubmit = function (event) {
      if (schedulesHidden) schedulesHidden.value = buildSchedules();
      try {
        const stepsHidden = document.getElementById("steps-hidden");
        if (stepsHidden) {
          const steps = serializeSteps("steps-container");
          stepsHidden.value = JSON.stringify(steps);
        }
        const postRunStepsHidden = document.getElementById("post-run-steps-hidden");
        if (postRunStepsHidden) {
          const postRunSteps = serializeSteps("post-run-steps-container");
          postRunStepsHidden.value = JSON.stringify(postRunSteps);
        }
        return true;
      } catch (err) {
        window.alert(err.message || "Please fill in all required arguments.");
        if (event) event.preventDefault();
        return false;
      }
    };

    // Initial preview trigger; subsequent changes are dispatched through Alpine.
    schedulePreviewUpdate();
  }
})();
