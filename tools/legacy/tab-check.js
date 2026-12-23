// Separate attended diagnostic from PR #712. Only the organizer file carries the
// binaries. The 4.x installer, the Qt 6 trial and arbitrary ZIPs cannot enter here.
const tabPilot = (() => {
  const devices = {
    391: ["N365", "Clara BW"],
    393: ["N367", "Clara Colour"],
    390: ["N428", "Libra Colour"],
  };
  const builds = ["5.18.270971", "6.0.279225", "6.1.286258"];
  const packHash = "06e8f277257c74e7a647dcdcd37f9a8a063cb0d955ea7159f4e6cfda108ac3be";
  const updateHash = "264a4bc058196127854fb84dd4fdb077ed6c0e9608cc25d6fba68cd5b00adcaf";
  const doctorHash = "2bba131828b31bdce9184c2f36931f58694b5b709c30b22cb605961972e183f3";
  const folder = "cobalt-tab",
    slot = "Kobo.tgz",
    owner = "web-check.txt",
    doctor = "kobo-doctor";
  const reserve = "space-check",
    reserveBytes = 8 * 1024 * 1024;
  const mode = "probe\n";
  const keys = ["event_fifo", "session_bus", "dbus_send", "sickel", "bootcount", "reboot", "supplicant"];
  const receipt = (info, created) =>
    "CT1 " +
    info.id +
    " " +
    info.firmware +
    " " +
    packHash +
    " " +
    (created ? "new" : "existing") +
    "\n";

  async function unpack(file) {
    if (!file || file.size !== 1039876) throw Error();
    const bytes = await file.arrayBuffer();
    if ((await hash(bytes)) !== packHash) throw Error();
    const data = JSON.parse(new TextDecoder().decode(bytes));
    const decode = (value) => Uint8Array.from(atob(value), (c) => c.charCodeAt(0));
    const binary = decode(data.doctor),
      update = decode(data.update);
    if ((await hash(binary)) !== doctorHash || (await hash(update)) !== updateHash) throw Error();
    return { binary, update };
  }

  async function pending(system) {
    for (const name of ["KoboRoot.tgz", "update.tar", "update.tar.tmp", "manifest.md5sum"]) {
      if (await find(system, name)) return true;
    }
    return !!(await find(system, "upgrade", true));
  }

  async function observe(file, info) {
    const data = await file.getFile();
    if (!data.size || data.size > 262144) throw Error();
    const bytes = await data.arrayBuffer();
    const report = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
    const item = report?.observed;
    const identity = item?.identity;
    if (
      report?.schema !== "cobalt.hardware-observation" ||
      report.version !== 1 ||
      report.origin !== "cobalt-device-probe" ||
      identity?.serial_prefix !== info.device[0] ||
      identity.device_code !== Number(info.id) ||
      identity.firmware_version !== info.firmware ||
      !keys.every((k) => typeof report.tab_checks?.[k] === "boolean")
    )
      throw Error();
    // Never display raw JSON, paths, serials or text supplied by a device.
    const issues = keys.filter((k) => !report.tab_checks[k]);
    if (identity.kernel_release !== "4.9.77") issues.push("kernel");
    if (!item.touch) issues.push("touch");
    if (!item.framebuffer) issues.push("display");
    return {
      bytes,
      code: await hash(bytes),
      summary: issues.length ? "Review: " + issues.join(", ") : "Observations recorded",
    };
  }

  async function inspectTab(root, system, version, fields, id) {
    const device = devices[id],
      firmware = fields[2];
    if (
      !device ||
      version.length > 512 ||
      !/^[ -~]+$/.test(version.trim()) ||
      fields.length !== 6 ||
      fields[0].length < 5 ||
      !fields[0].startsWith(device[0]) ||
      !builds.includes(firmware)
    )
      return { state: "tabOther" };
    const adds = await find(root, ".adds", true);
    const dir = await find(adds, folder, true);
    const info = { id, device, firmware, serial: fields[0], system, adds, dir, version };
    const hold = { ...info, state: "tabHold" };
    if (await pending(info.system)) return hold;
    const queued = await find(info.system, slot);
    if (!dir) {
      if (queued) return hold;
      if (!window.showSaveFilePicker) return { ...info, state: "tabBrowser" };
      for (const name of ["cobalt", "cobalt.prev", "cobalt.next", "cobalt.staging", "nm", kit]) {
        if (await find(adds, name, true)) return hold;
      }
      if ((await find(adds, "cobalt.owner")) || (await find(adds, "cobalt-launch.sh"))) return hold;
      return { ...info, state: "tabOffer" };
    }

    // A CLI diagnostic, old session, trial or another owner's files have no
    // matching web receipt. Never adopt or delete them.
    const marker = await read(await find(dir, owner), 192);
    const created = marker === receipt(info, true);
    if (!created && marker !== receipt(info, false)) return hold;
    for await (const key of dir.keys()) {
      if (![owner, doctor, "mode", "report.json", reserve].includes(key)) return hold;
    }
    const program = await find(dir, doctor),
      selection = await find(dir, "mode");
    const result = await find(dir, "report.json"),
      space = await find(dir, reserve);
    if (
      (program && !(await verified(program, 643468, doctorHash))) ||
      (selection && (await read(selection, 16)) !== mode) ||
      (space && !(await verified(space, reserveBytes, await hash(new Uint8Array(reserveBytes))))) ||
      (queued && (result || !(await verified(queued, 40988, updateHash))))
    )
      return hold;
    let report;
    if (result) {
      try {
        report = await observe(result, info);
      } catch {
        return hold;
      }
    }
    return {
      ...info,
      created,
      queued,
      program,
      selection,
      space,
      report,
      code: report?.code,
      state: queued ? "tabCancel" : report ? "tabReport" : "tabMissing",
    };
  }

  async function stage(root, info, files) {
    const undo = [];
    async function create(parent, name) {
      if (await find(parent, name, true)) throw Error();
      const child = await parent.getDirectoryHandle(name, { create: true });
      undo.push(() => parent.removeEntry(name));
      return child;
    }
    async function put(parent, name, bytes) {
      await writeNew(parent, name, bytes);
      undo.push(async () => {
        const file = await find(parent, name);
        if (!file || !(await verified(file, bytes.length, await hash(bytes)))) throw Error();
        await parent.removeEntry(name);
      });
    }
    try {
      const adds = info.adds || (await create(root, ".adds"));
      const dir = await create(adds, folder);
      await put(dir, owner, encode(receipt(info, !info.adds)));
      // The picker cannot report free space on a removable volume. Hold
      // the same margin as the CLI until all the data has been checked.
      await put(dir, reserve, new Uint8Array(reserveBytes));
      await put(dir, "mode", encode(mode));
      await put(dir, doctor, files.binary);
      const current = await inspect(root);
      if (
        current.state !== "tabMissing" ||
        current.version !== info.version ||
        !current.space ||
        !current.selection ||
        !current.program
      )
        throw Error();
      await put(info.system, slot, files.update);
      const staged = await inspect(root);
      if (
        staged.state !== "tabCancel" ||
        staged.version !== info.version ||
        !staged.space ||
        !staged.selection ||
        !staged.program
      )
        throw Error();
      await dir.removeEntry(reserve);
    } catch (error) {
      for (const rollback of undo.reverse()) await rollback();
      throw error;
    }
  }

  async function cleanup(root, info) {
    // Recheck after backup I/O. Reopening the page must never turn a
    // different report, pending update or prior session into our own.
    const latest = await inspect(root);
    if (
      latest.version !== info.version ||
      latest.state !== info.state ||
      latest.code !== info.code ||
      latest.created !== info.created
    )
      throw Error();
    if (info.queued) await info.system.removeEntry(slot);
    if (info.program) await info.dir.removeEntry(doctor);
    if (info.selection) await info.dir.removeEntry("mode");
    if (info.space) await info.dir.removeEntry(reserve);
    if (info.report) await info.dir.removeEntry("report.json");
    await info.dir.removeEntry(owner);
    await info.adds.removeEntry(folder);
    if ((await find(info.adds, folder, true)) || (await find(info.system, slot))) throw Error();
    if (info.created && (await info.adds.keys().next()).done) await root.removeEntry(".adds");
  }
  function offer(root, info) {
    show(
      info,
      "Model and firmware match",
      "<p>No changes made. You can safely eject now. Share the model and firmware above if you want to volunteer.</p>" +
        '<details id="attended"><summary>Run the diagnostic with your organizer</summary>' +
        "<p><strong>Use a backed-up spare only.</strong> This installs a temporary Cobalt tab inside the Kobo reader app. A crash before the tab removes itself could cause a boot loop and require a factory reset, erasing local data. USB cleanup cannot fix that.</p>" +
        "<p>Only continue with a charged reader and someone who can help you recover it. Select the diagnostic file the organizer provided. Keep it on the computer.</p>" +
        '<input id="tabFile" type="file" aria-label="Organizer diagnostic file"><p id="verified" role="status"></p>' +
        '<label class="consent"><input id="consent" type="checkbox"> My organizer is here. I backed up this spare, know how to recover it and accept the risk of data loss.</label>' +
        '<label class="consent">Type <code id="phrase"></code> to confirm <input id="confirm" autocomplete="off" spellcheck="false" type="text"></label>' +
        '<button id="action" disabled>Set up diagnostic</button></details>',
    );
    const phrase = "TEST " + info.device[0] + " " + info.firmware;
    $("phrase").textContent = phrase;
    let files = null;
    const update = () => {
      $("action").disabled =
        !files || !$("consent").checked || $("confirm").value !== phrase || choose.disabled;
    };
    $("consent").onchange = update;
    $("confirm").oninput = update;
    $("tabFile").onchange = async (event) => {
      const input = event.target,
        file = input.files[0];
      files = null;
      update();
      const checked = await unpack(file).catch(() => null);
      if (input !== $("tabFile") || input.files[0] !== file) return;
      files = checked;
      $("verified").textContent = checked
        ? "Diagnostic verified."
        : "File not recognized. Ask the organizer for the correct diagnostic.";
      update();
    };
    confirmAction(root, info, async (current) => {
      $("tabFile").disabled = true;
      $("confirm").disabled = true;
      await stage(root, current, files);
      show(
        { ...info, state: "tabRun" },
        "Let the reader restart",
        "<ol><li>Safely eject, unplug and wait for the update to finish. Do not interrupt it.</li>" +
          "<li>On Home, wait up to 45 seconds for <b>Cobalt</b>. Tap it once and wait for <b>Saved</b>. If the tab is missing, you see an error or the reader freezes, stop and contact your organizer.</li>" +
          "<li>Restart normally. Check that Cobalt is gone and your books open. Reconnect, tap <b>Connect</b> and choose the drive again to save your report and finish cleanup.</li></ol>",
      );
    });
  }

  function collect(root, info) {
    const cancel = info.state === "tabCancel";
    const report = info.report;
    const status = report ? '<output id="result"></output>' : "";
    show(
      info,
      cancel
        ? "The diagnostic update is pending"
        : report
          ? "Diagnostic recorded"
          : "No diagnostic report",
      (cancel
        ? "<p>Cancel the verified pending package before ejecting. This removes the staged diagnostic files.</p>"
        : (report
            ? status +
              "<p>This is a hardware observation only. Share just the line above. Keep the full report private for the organizer to review.</p>" +
              '<button id="backup" class="btn">Save report on computer</button><p role="status" id="saved"></p>'
            : "<p>The test did not produce a usable result. Ask the organizer to check the reader before removing files.</p>") +
          "<p>USB cannot inspect system files. If the tab is still visible or the Kobo is unstable, stop and ask for help.</p>" +
          '<label class="consent"><input type="checkbox" id="consent"> I restarted the reader, the Cobalt tab is gone and the reader works normally.</label>') +
        '<button id="action" ' +
        (cancel ? "" : "disabled") +
        ">" +
        (cancel ? "Cancel diagnostic install" : "Remove diagnostic files") +
        "</button>",
    );
    const line = report ? "CT1 " + info.id + " · " + info.firmware + " · " + report.summary : "";
    let backup = null;
    const update = () => {
      $("action").disabled =
        (!cancel && !$("consent").checked) || (!!report && !backup) || choose.disabled;
    };
    if (!cancel) $("consent").onchange = update;
    if (report) {
      $("result").textContent = line;
      const button = $("backup"),
        note = $("saved");
      button.onclick = async () => {
        button.disabled = true;
        choose.disabled = true;
        update();
        try {
          const destination = await window.showSaveFilePicker({
            suggestedName: "Kobo-" + info.id + "-" + info.firmware + ".json",
            startIn: "downloads",
          });
          if ((await root.resolve(destination)) !== null || (await destination.getFile()).size !== 0)
            throw Error();
          const writer = await destination.createWritable();
          await writer.write(report.bytes);
          await writer.close();
          if (!(await verified(destination, report.bytes.byteLength, report.code))) throw Error();
          backup = destination;
          note.textContent = "Report saved and verified.";
        } catch {
          note.textContent = "Choose a new file on this computer. Your report is still on the Kobo.";
        } finally {
          choose.disabled = false;
          button.disabled = !!backup;
          update();
        }
      };
    }
    confirmAction(root, info, async (current) => {
      if (
        current.report &&
        (!backup || !(await verified(backup, current.report.bytes.byteLength, current.code)))
      )
        throw Error();
      await cleanup(root, current);
      show(
        current,
        cancel ? "Diagnostic install cancelled" : "USB cleanup complete",
        "<p>Verified test files removed. Safely eject your Kobo.</p>" + status,
      );
      if (report) $("result").textContent = line;
    });
  }

  function renderTab(root, info) {
    switch (info.state) {
      case "tabOther":
        return show(
          {},
          "This build is outside the pilot",
          "<p>We could not confirm an exact model, product and firmware match. No changes made. Do not change firmware for this check.</p>",
        );
      case "tabHold":
        return show(
          info,
          "Contact the pilot organizer",
          "<p>There is an update, an existing setup or a file we couldn’t verify. No changes made. Keep the reader connected and get help before ejecting.</p>",
        );
      case "tabBrowser":
        return show(
          info,
          "Model check complete",
          "<p>No changes made. To run the diagnostic, open this page in desktop Chrome or Edge so the report can be saved.</p>",
        );
      case "tabOffer":
        return offer(root, info);
      case "tabReport":
      case "tabCancel":
      case "tabMissing":
        return collect(root, info);
      default:
        throw Error();
    }
  }
  return { inspect: inspectTab, render: renderTab };
})();
