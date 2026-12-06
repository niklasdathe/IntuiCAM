#!/usr/bin/env python3
"""Read a LinuxCNC .ini file using LinuxCNC's own `inivar` utility and emit JSON.

Original tool for IntuiCAM differential verification (MIT OR Apache-2.0).
"""

import argparse
import json
import os
import subprocess
import sys


MM_PER_INCH = 25.4


def inivar_cmd(linuxcnc_dir: str, ini_path: str, section: str, var: str) -> str | None:
    bin_path = os.path.join(linuxcnc_dir, "bin", "inivar")
    env = os.environ.copy()
    lib_dir = os.path.join(linuxcnc_dir, "lib")
    env["LD_LIBRARY_PATH"] = (
        f"{lib_dir}:{env['LD_LIBRARY_PATH']}" if env.get("LD_LIBRARY_PATH") else lib_dir
    )
    env["PATH"] = f"{os.path.join(linuxcnc_dir, 'bin')}:{env.get('PATH', '')}"
    proc = subprocess.run(
        [bin_path, "-ini", ini_path, "-var", var, "-sec", section],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        return None
    val = proc.stdout.strip()
    return val if val != "" else None


def get_float(linuxcnc_dir: str, ini_path: str, section: str, var: str) -> float | None:
    raw = inivar_cmd(linuxcnc_dir, ini_path, section, var)
    if raw is None:
        return None
    return float(raw)


def joint_for_axis(coords: str | None, axis: str) -> int | None:
    if not coords:
        return None
    letters = [c.upper() for c in coords if c.isalpha()]
    try:
        return letters.index(axis.upper())
    except ValueError:
        return None


def axis_float(
    linuxcnc_dir: str,
    ini_path: str,
    coords: str | None,
    axis: str,
    legacy_idx: int,
    var: str,
) -> float | None:
    v = get_float(linuxcnc_dir, ini_path, f"AXIS_{axis.upper()}", var)
    if v is not None:
        return v
    j = joint_for_axis(coords, axis)
    if j is not None:
        v = get_float(linuxcnc_dir, ini_path, f"JOINT_{j}", var)
        if v is not None:
            return v
    return get_float(linuxcnc_dir, ini_path, f"AXIS_{legacy_idx}", var)


def linear_unit_scale(raw: str | None) -> float:
    if raw is None:
        raise ValueError("missing [TRAJ] LINEAR_UNITS")
    norm = raw.strip().lower()
    if norm in ("mm", "metric"):
        return 1.0
    if norm == "cm":
        return 10.0
    if norm in ("inch", "imperial", "in"):
        return MM_PER_INCH
    raise ValueError(f"unsupported LINEAR_UNITS: {raw!r}")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--linuxcnc-dir", default=os.environ.get("LINUXCNC_DIR"))
    ap.add_argument("--ini", required=True)
    args = ap.parse_args()
    if not args.linuxcnc_dir:
        print("missing --linuxcnc-dir or LINUXCNC_DIR", file=sys.stderr)
        return 2

    lcnc = os.path.abspath(args.linuxcnc_dir)
    ini = os.path.abspath(args.ini)

    linear_units_raw = inivar_cmd(lcnc, ini, "TRAJ", "LINEAR_UNITS")
    scale = linear_unit_scale(linear_units_raw)
    coords = inivar_cmd(lcnc, ini, "TRAJ", "COORDINATES")

    lathe_raw = inivar_cmd(lcnc, ini, "DISPLAY", "LATHE")
    is_lathe = (lathe_raw or "").strip().lower() in ("1", "true", "yes", "on")

    x_min = axis_float(lcnc, ini, coords, "X", 0, "MIN_LIMIT")
    x_max = axis_float(lcnc, ini, coords, "X", 0, "MAX_LIMIT")
    z_min = axis_float(lcnc, ini, coords, "Z", 2, "MIN_LIMIT")
    z_max = axis_float(lcnc, ini, coords, "Z", 2, "MAX_LIMIT")

    vx = axis_float(lcnc, ini, coords, "X", 0, "MAX_VELOCITY")
    vz = axis_float(lcnc, ini, coords, "Z", 2, "MAX_VELOCITY")
    traj_v = get_float(lcnc, ini, "TRAJ", "MAX_LINEAR_VELOCITY")
    if traj_v is None:
        traj_v = get_float(lcnc, ini, "TRAJ", "MAX_VELOCITY")

    ax = axis_float(lcnc, ini, coords, "X", 0, "MAX_ACCELERATION")
    az = axis_float(lcnc, ini, coords, "Z", 2, "MAX_ACCELERATION")
    traj_a = get_float(lcnc, ini, "TRAJ", "MAX_LINEAR_ACCELERATION")
    if traj_a is None:
        traj_a = get_float(lcnc, ini, "TRAJ", "MAX_ACCELERATION")

    max_rpm = get_float(lcnc, ini, "SPINDLE_0", "MAX_FORWARD_VELOCITY")
    if max_rpm is None:
        max_rpm = get_float(lcnc, ini, "DISPLAY", "MAX_SPINDLE_0_SPEED")

    tc_raw = inivar_cmd(lcnc, ini, "EMCIO", "TOOL_CHANGE_POSITION")
    tc_pos = None
    if tc_raw is not None:
        nums = [float(tok) for tok in tc_raw.split()]
        if len(nums) >= 3:
            tc_pos = [nums[2] * scale, nums[0] * scale]

    out = {
        "linear_units_raw": linear_units_raw,
        "linear_unit_mm": scale,
        "is_lathe": is_lathe,
        "machine_name": inivar_cmd(lcnc, ini, "EMC", "MACHINE"),
        "tool_table": inivar_cmd(lcnc, ini, "EMCIO", "TOOL_TABLE"),
        "x_min_mm": None if x_min is None else x_min * scale,
        "x_max_mm": None if x_max is None else x_max * scale,
        "z_min_mm": None if z_min is None else z_min * scale,
        "z_max_mm": None if z_max is None else z_max * scale,
        "traj_max_vel_mm_min": None if traj_v is None else traj_v * scale * 60.0,
        "x_max_vel_mm_min": None if vx is None else vx * scale * 60.0,
        "z_max_vel_mm_min": None if vz is None else vz * scale * 60.0,
        "traj_max_vel_mm_s": None if traj_v is None else traj_v * scale,
        "x_max_vel_mm_s": None if vx is None else vx * scale,
        "z_max_vel_mm_s": None if vz is None else vz * scale,
        "x_max_accel_mm_s2": None if ax is None else ax * scale,
        "z_max_accel_mm_s2": None if az is None else az * scale,
        "traj_max_accel_mm_s2": None if traj_a is None else traj_a * scale,
        "max_rpm": max_rpm,
        "tool_change_position_zr_mm": tc_pos,
    }
    print(json.dumps(out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
