#!/usr/bin/env python3
"""Run a G-code program inside a headless virtual LinuxCNC (`uspace`) lathe.

Original verification harness for IntuiCAM (MIT OR Apache-2.0). Invokes LinuxCNC via
its command-line launcher (`scripts/linuxcnc`) and Python status/command IPC.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time


MM_PER_INCH = 25.4


def strip_comment(line: str) -> str:
    for idx, ch in enumerate(line):
        if ch in ("#", ";"):
            return line[:idx]
    return line


def linear_unit_scale(raw: str | None) -> float:
    norm = (raw or "mm").strip().lower()
    if norm in ("mm", "metric"):
        return 1.0
    if norm == "cm":
        return 10.0
    if norm in ("inch", "imperial", "in"):
        return MM_PER_INCH
    return 1.0


def rewrite_ini(
    src_ini_path: str,
    dst_ini_path: str,
    *,
    display_cmd: str,
    param_file: str,
    tool_table: str,
    extra_halfile: str | None = None,
) -> tuple[float, float]:
    """Rewrite file-path keys inside an INI copy without altering machine limits."""
    ini_dir = os.path.dirname(os.path.abspath(src_ini_path))
    linear_units_raw: str | None = None
    max_feed_override = 1.0

    with open(src_ini_path, "r", encoding="utf-8") as fh:
        lines = fh.readlines()

    section: str | None = None
    out: list[str] = []
    saw_display = False
    saw_param = False
    saw_tool = False
    added_extra_hal = False

    for line in lines:
        clean = strip_comment(line).strip()
        if clean.startswith("[") and "]" in clean:
            # Flush missing keys at end of prior section if needed.
            if section == "DISPLAY" and not saw_display:
                out.append(f"DISPLAY = {display_cmd}\n")
                saw_display = True
            elif section == "RS274NGC" and not saw_param:
                out.append(f"PARAMETER_FILE = {param_file}\n")
                saw_param = True
            elif section == "EMCIO" and not saw_tool:
                out.append(f"TOOL_TABLE = {tool_table}\n")
                saw_tool = True
            elif section == "HAL" and extra_halfile and not added_extra_hal:
                out.append(f"HALFILE = {extra_halfile}\n")
                added_extra_hal = True
            section = clean[1 : clean.index("]")].strip()
            out.append(line)
            continue

        if section is not None and "=" in clean:
            key_raw, val_raw = clean.split("=", 1)
            key = key_raw.strip()
            val = val_raw.strip()

            if section == "TRAJ" and key == "LINEAR_UNITS":
                linear_units_raw = val
            elif section == "DISPLAY" and key == "MAX_FEED_OVERRIDE":
                try:
                    max_feed_override = float(val)
                except ValueError:
                    pass

            if section == "DISPLAY" and key == "DISPLAY":
                out.append(f"DISPLAY = {display_cmd}\n")
                saw_display = True
                continue
            if section == "RS274NGC" and key == "PARAMETER_FILE":
                out.append(f"PARAMETER_FILE = {param_file}\n")
                saw_param = True
                continue
            if section == "EMCIO" and key == "TOOL_TABLE":
                out.append(f"TOOL_TABLE = {tool_table}\n")
                saw_tool = True
                continue
            if section == "HAL" and key == "HALFILE":
                if not val.startswith("LIB:") and not os.path.isabs(val):
                    parts = val.split(None, 1)
                    rel_path = parts[0]
                    abs_path = os.path.abspath(os.path.join(ini_dir, rel_path))
                    if len(parts) > 1:
                        out.append(f"HALFILE = {abs_path} {parts[1]}\n")
                    else:
                        out.append(f"HALFILE = {abs_path}\n")
                else:
                    out.append(line)
                continue

        out.append(line)

    if section == "DISPLAY" and not saw_display:
        out.append(f"DISPLAY = {display_cmd}\n")
    elif section == "RS274NGC" and not saw_param:
        out.append(f"PARAMETER_FILE = {param_file}\n")
    elif section == "EMCIO" and not saw_tool:
        out.append(f"TOOL_TABLE = {tool_table}\n")
    elif section == "HAL" and extra_halfile and not added_extra_hal:
        out.append(f"HALFILE = {extra_halfile}\n")
        added_extra_hal = True

    if extra_halfile and not added_extra_hal:
        out.append(f"\n[HAL]\nHALFILE = {extra_halfile}\n")

    with open(dst_ini_path, "w", encoding="utf-8") as fh:
        fh.writelines(out)

    return linear_unit_scale(linear_units_raw), max_feed_override


def run_outer(args: argparse.Namespace) -> int:
    lcnc = args.linuxcnc_dir
    if not lcnc:
        print("missing --linuxcnc-dir or LINUXCNC_DIR", file=sys.stderr)
        return 2
    lcnc = os.path.abspath(lcnc)
    launcher = os.path.join(lcnc, "scripts", "linuxcnc")
    rip_env = os.path.join(lcnc, "scripts", "rip-environment")
    if not os.path.exists(launcher) or not os.path.exists(rip_env):
        print(f"LinuxCNC not built at {lcnc}", file=sys.stderr)
        return 2

    src_ini = os.path.abspath(args.ini)
    src_ngc = os.path.abspath(args.ngc)
    src_tbl = os.path.abspath(args.tool_table) if args.tool_table else None

    with tempfile.TemporaryDirectory(prefix="intuicam_lcnc_sim_") as tmp:
        ngc_copy = os.path.join(tmp, "program.ngc")
        shutil.copy2(src_ngc, ngc_copy)

        tbl_copy = os.path.join(tmp, "tool.tbl")
        if src_tbl:
            shutil.copy2(src_tbl, tbl_copy)
        else:
            with open(tbl_copy, "w", encoding="utf-8") as fh:
                fh.write("T1 P1 D0.0 Q0\n")

        var_path = os.path.join(tmp, "sim.var")
        with open(var_path, "w", encoding="utf-8") as fh:
            fh.write("")

        ini_copy = os.path.join(tmp, "machine.ini")
        driver_sh = os.path.join(tmp, "display_driver.sh")
        driver_cfg = os.path.join(tmp, "driver_cfg.json")
        result_path = os.path.join(tmp, "result.json")

        wants_probe = (
            args.probe_z_le is not None
            or args.probe_x_le is not None
            or args.probe_always is not None
        )
        probe_hal = os.path.join(tmp, "probe_sim.hal") if wants_probe else None

        unit_mm, max_override = rewrite_ini(
            src_ini,
            ini_copy,
            display_cmd=driver_sh,
            param_file=var_path,
            tool_table=tbl_copy,
            extra_halfile=probe_hal,
        )

        if probe_hal:
            hal_lines: list[str] = []
            if args.probe_always is not None:
                val = 1 if int(args.probe_always) != 0 else 0
                hal_lines.append(f"setp motion.probe-input {val}\n")
            elif args.probe_z_le is not None:
                thresh = args.probe_z_le / unit_mm
                hal_lines.extend([
                    "loadrt comp names=probe_z\n",
                    "addf probe_z servo-thread\n",
                    f"setp probe_z.in1 {thresh:.6f}\n",
                    "net j1-pos => probe_z.in0\n",
                    "net probe-in <= probe_z.out => motion.probe-input\n",
                ])
            elif args.probe_x_le is not None:
                thresh = args.probe_x_le / unit_mm
                hal_lines.extend([
                    "loadrt comp names=probe_x\n",
                    "addf probe_x servo-thread\n",
                    f"setp probe_x.in1 {thresh:.6f}\n",
                    "net j0-pos => probe_x.in0\n",
                    "net probe-in <= probe_x.out => motion.probe-input\n",
                ])
            with open(probe_hal, "w", encoding="utf-8") as fh:
                fh.writelines(hal_lines)

        effective_override = min(max(args.feed_override, 0.01), max(max_override, 1.0))
        with open(driver_cfg, "w", encoding="utf-8") as fh:
            json.dump(
                {
                    "program": ngc_copy,
                    "g54_x": args.g54_x,
                    "g54_z": args.g54_z,
                    "feed_override": effective_override,
                    "timeout": args.timeout,
                    "unit_mm": unit_mm,
                    "result": result_path,
                },
                fh,
            )

        self_path = os.path.abspath(__file__)
        with open(driver_sh, "w", encoding="utf-8") as fh:
            fh.write(
                f"#!/bin/sh\nexec {sys.executable} {self_path} --driver --config {driver_cfg} \"$@\"\n"
            )
        os.chmod(driver_sh, 0o755)

        env = os.environ.copy()
        env.pop("DISPLAY", None)
        cmd = [
            "bash",
            "-c",
            f'source "{rip_env}" && exec "{launcher}" -r "{ini_copy}"',
        ]
        try:
            proc = subprocess.run(
                cmd,
                env=env,
                capture_output=True,
                text=True,
                timeout=args.timeout + 25.0,
                check=False,
            )
            lcnc_rc = proc.returncode
            lcnc_stdout = proc.stdout
            lcnc_stderr = proc.stderr
        except subprocess.TimeoutExpired as exc:
            lcnc_rc = -1
            lcnc_stdout = (exc.stdout or b"").decode("utf-8", errors="replace") if isinstance(exc.stdout, bytes) else (exc.stdout or "")
            lcnc_stderr = (exc.stderr or b"").decode("utf-8", errors="replace") if isinstance(exc.stderr, bytes) else (exc.stderr or "")

        if os.path.exists(result_path):
            with open(result_path, "r", encoding="utf-8") as fh:
                payload = json.load(fh)
            payload["linuxcnc_returncode"] = lcnc_rc
        else:
            payload = {
                "ok": False,
                "timed_out": lcnc_rc == -1,
                "soft_limit_error": False,
                "errors": [
                    f"LinuxCNC exited before simulation finished (rc={lcnc_rc})",
                    lcnc_stderr[-1200:] if lcnc_stderr else lcnc_stdout[-1200:],
                ],
                "messages": [],
                "m00_pauses": 0,
                "tools_seen": [],
                "g54_offset_mm": None,
                "observed_x_min_mm": None,
                "observed_x_max_mm": None,
                "observed_z_min_mm": None,
                "observed_z_max_mm": None,
                "motion_elapsed_s": None,
                "program_elapsed_s": None,
                "peak_vel_mm_s": None,
                "probe_tripped": False,
                "probed_position_mm": None,
                "linuxcnc_returncode": lcnc_rc,
            }

        if args.result:
            with open(args.result, "w", encoding="utf-8") as fh:
                json.dump(payload, fh, indent=2)

        print(json.dumps(payload))
        return 0 if os.path.exists(result_path) else 1


def drain_errors(err_chan, errors: list[str], linuxcnc_mod, messages: list[str] | None = None) -> None:
    while True:
        msg = err_chan.poll()
        if msg is None:
            break
        kind, text = msg
        cleaned = text.strip()
        if not cleaned:
            continue
        if kind in (linuxcnc_mod.NML_ERROR, linuxcnc_mod.OPERATOR_ERROR):
            if cleaned not in errors:
                errors.append(cleaned)
        elif messages is not None and kind in (
            linuxcnc_mod.OPERATOR_DISPLAY,
            linuxcnc_mod.OPERATOR_TEXT,
            linuxcnc_mod.NML_DISPLAY,
            linuxcnc_mod.NML_TEXT,
        ):
            messages.append(cleaned)


def is_soft_limit_msg(msg: str) -> bool:
    low = msg.lower()
    return (
        "limit" in low
        or "exceed" in low
        or "bounds" in low
        or bool(re.search(r"\bjoint \d+ on limit\b", low))
    )


def run_driver(cfg_path: str) -> int:
    import linuxcnc  # noqa: PLC0415

    with open(cfg_path, "r", encoding="utf-8") as fh:
        cfg = json.load(fh)

    program = cfg["program"]
    g54_x = float(cfg["g54_x"])
    g54_z = float(cfg["g54_z"])
    feed_override = float(cfg["feed_override"])
    timeout = float(cfg["timeout"])
    unit_mm = float(cfg.get("unit_mm", 1.0))
    result_path = cfg["result"]

    errors: list[str] = []
    messages: list[str] = []
    tools_seen: list[int] = []
    m00_pauses = 0
    timed_out = False
    g54_offset_mm: list[float] | None = None
    x_min = float("inf")
    x_max = float("-inf")
    z_min = float("inf")
    z_max = float("-inf")
    motion_start_t: float | None = None
    motion_end_t: float | None = None
    program_elapsed_s: float | None = None
    peak_vel_mm_s = 0.0

    s = linuxcnc.stat()
    c = linuxcnc.command()
    e = linuxcnc.error_channel()

    # Wait for NML status channel to come online.
    boot_deadline = time.monotonic() + 10.0
    while True:
        try:
            s.poll()
            break
        except linuxcnc.error:
            if time.monotonic() >= boot_deadline:
                errors.append("timed out waiting for linuxcnc.stat()")
                write_result(
                    result_path,
                    ok=False,
                    timed_out=True,
                    errors=errors,
                    messages=messages,
                    m00_pauses=0,
                    tools_seen=[],
                    g54_offset_mm=None,
                    bounds=None,
                )
                return 1
            time.sleep(0.02)

    drain_errors(e, errors, linuxcnc, messages)

    def record_sample(track_motion: bool = False) -> None:
        nonlocal x_min, x_max, z_min, z_max, motion_start_t, motion_end_t, peak_vel_mm_s
        pos = s.actual_position
        x_mm = pos[0] * unit_mm
        z_mm = pos[2] * unit_mm
        x_min = min(x_min, x_mm)
        x_max = max(x_max, x_mm)
        z_min = min(z_min, z_mm)
        z_max = max(z_max, z_mm)
        t = int(s.tool_in_spindle)
        if t > 0 and (not tools_seen or tools_seen[-1] != t):
            if t not in tools_seen:
                tools_seen.append(t)
        if track_motion:
            vel_mm_s = float(s.current_vel) * unit_mm
            if vel_mm_s > peak_vel_mm_s:
                peak_vel_mm_s = vel_mm_s
            if vel_mm_s > 1e-3:
                now = time.monotonic()
                if motion_start_t is None:
                    motion_start_t = now
                motion_end_t = now

    try:
        c.state(linuxcnc.STATE_ESTOP_RESET)
        c.wait_complete(5.0)
        c.state(linuxcnc.STATE_ON)
        c.wait_complete(5.0)

        wait_until = time.monotonic() + 5.0
        while time.monotonic() < wait_until:
            s.poll()
            drain_errors(e, errors, linuxcnc, messages)
            if s.enabled:
                break
            time.sleep(0.02)

        c.home(-1)
        c.wait_complete(5.0)
        wait_until = time.monotonic() + 5.0
        while time.monotonic() < wait_until:
            s.poll()
            drain_errors(e, errors, linuxcnc, messages)
            joints = max(1, int(s.joints))
            if all(s.homed[j] == 1 for j in range(joints)):
                break
            time.sleep(0.02)

        c.load_tool_table()
        c.wait_complete(5.0)

        c.mode(linuxcnc.MODE_MDI)
        c.wait_complete(5.0)
        c.mdi(f"G21 G8 G10 L2 P1 X{g54_x:.6f} Z{g54_z:.6f}")
        c.wait_complete(5.0)
        s.poll()
        drain_errors(e, errors, linuxcnc, messages)
        g54_offset_mm = [s.g5x_offset[0] * unit_mm, s.g5x_offset[2] * unit_mm]

        if not errors:
            c.mode(linuxcnc.MODE_AUTO)
            c.wait_complete(5.0)
            if feed_override > 0:
                c.feedrate(feed_override)
                c.wait_complete(2.0)

            c.program_open(program)
            c.wait_complete(5.0)
            s.poll()
            drain_errors(e, errors, linuxcnc, messages)

        if not errors:
            c.auto(linuxcnc.AUTO_RUN, 0)
            saw_active = False
            was_paused = False
            poll_dt = 0.002 if feed_override <= 1.5 else 0.01
            start_t = time.monotonic()
            deadline = start_t + timeout

            while True:
                s.poll()
                drain_errors(e, errors, linuxcnc, messages)
                record_sample(track_motion=True)

                paused = bool(s.paused or s.interp_state == linuxcnc.INTERP_PAUSED)
                if paused and not was_paused:
                    m00_pauses += 1
                    c.auto(linuxcnc.AUTO_RESUME)
                was_paused = paused

                active = (
                    s.interp_state != linuxcnc.INTERP_IDLE
                    or s.exec_state != linuxcnc.EXEC_DONE
                    or s.queue > 0
                )
                if active:
                    saw_active = True

                if errors and s.interp_state == linuxcnc.INTERP_IDLE:
                    break
                if saw_active and s.interp_state == linuxcnc.INTERP_IDLE and not paused and s.queue == 0:
                    program_elapsed_s = time.monotonic() - start_t
                    time.sleep(0.05)
                    s.poll()
                    drain_errors(e, errors, linuxcnc, messages)
                    record_sample(track_motion=True)
                    break
                if not saw_active and (time.monotonic() - start_t) > 1.0 and s.interp_state == linuxcnc.INTERP_IDLE:
                    break
                if time.monotonic() >= deadline:
                    timed_out = True
                    errors.append(f"simulation timed out after {timeout:.1f}s")
                    c.abort()
                    break
                time.sleep(poll_dt)

    except Exception as exc:  # noqa: BLE001
        errors.append(f"driver exception: {exc}")

    try:
        s.poll()
    except linuxcnc.error:
        pass
    drain_errors(e, errors, linuxcnc, messages)
    bounds = (
        (x_min, x_max, z_min, z_max)
        if x_min != float("inf") and z_min != float("inf")
        else None
    )
    motion_elapsed_s = (
        None
        if motion_start_t is None or motion_end_t is None
        else max(0.0, motion_end_t - motion_start_t)
    )
    probe_tripped = bool(getattr(s, "probe_tripped", False))
    raw_probe = getattr(s, "probed_position", None)
    probed_position_mm = (
        [raw_probe[0] * unit_mm, raw_probe[2] * unit_mm] if raw_probe is not None else None
    )
    ok = (len(errors) == 0) and (not timed_out)
    write_result(
        result_path,
        ok=ok,
        timed_out=timed_out,
        errors=errors,
        messages=messages,
        m00_pauses=m00_pauses,
        tools_seen=tools_seen,
        g54_offset_mm=g54_offset_mm,
        bounds=bounds,
        motion_elapsed_s=motion_elapsed_s,
        program_elapsed_s=program_elapsed_s,
        peak_vel_mm_s=peak_vel_mm_s if motion_start_t is not None else None,
        probe_tripped=probe_tripped,
        probed_position_mm=probed_position_mm,
    )
    return 0


def write_result(
    path: str,
    *,
    ok: bool,
    timed_out: bool,
    errors: list[str],
    m00_pauses: int,
    tools_seen: list[int],
    g54_offset_mm: list[float] | None,
    bounds: tuple[float, float, float, float] | None,
    messages: list[str] | None = None,
    motion_elapsed_s: float | None = None,
    program_elapsed_s: float | None = None,
    peak_vel_mm_s: float | None = None,
    probe_tripped: bool = False,
    probed_position_mm: list[float] | None = None,
) -> None:
    payload = {
        "ok": ok,
        "timed_out": timed_out,
        "soft_limit_error": any(is_soft_limit_msg(m) for m in errors),
        "errors": errors,
        "messages": [] if messages is None else messages,
        "m00_pauses": m00_pauses,
        "tools_seen": tools_seen,
        "g54_offset_mm": g54_offset_mm,
        "observed_x_min_mm": None if bounds is None else bounds[0],
        "observed_x_max_mm": None if bounds is None else bounds[1],
        "observed_z_min_mm": None if bounds is None else bounds[2],
        "observed_z_max_mm": None if bounds is None else bounds[3],
        "motion_elapsed_s": motion_elapsed_s,
        "program_elapsed_s": program_elapsed_s,
        "peak_vel_mm_s": peak_vel_mm_s,
        "probe_tripped": probe_tripped,
        "probed_position_mm": probed_position_mm,
    }
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(payload, fh, indent=2)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--driver", action="store_true")
    ap.add_argument("--config")
    ap.add_argument("--linuxcnc-dir", default=os.environ.get("LINUXCNC_DIR"))
    ap.add_argument("--ini")
    ap.add_argument("--ngc")
    ap.add_argument("--tool-table")
    ap.add_argument("--g54-x", type=float, default=0.0)
    ap.add_argument("--g54-z", type=float, default=0.0)
    ap.add_argument("--feed-override", type=float, default=25.0)
    ap.add_argument("--timeout", type=float, default=30.0)
    ap.add_argument("--probe-z-le", type=float, default=None)
    ap.add_argument("--probe-x-le", type=float, default=None)
    ap.add_argument("--probe-always", type=int, default=None)
    ap.add_argument("--result")
    args, _unknown = ap.parse_known_args()

    if args.driver:
        if not args.config:
            print("missing --config in --driver mode", file=sys.stderr)
            return 2
        return run_driver(args.config)

    if not args.ini or not args.ngc:
        ap.error("--ini and --ngc are required")
    return run_outer(args)


if __name__ == "__main__":
    raise SystemExit(main())
