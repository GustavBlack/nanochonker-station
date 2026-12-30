"""Run the NanoChonker comparison fixtures with Basalt v0.11.0 on Windows."""
import argparse
import os
from pathlib import Path
import subprocess

RESERVES = {"desktop": 4096, "workstation": 6144, "performance": 1024}


def main():
    base = Path(os.environ.get("LOCALAPPDATA", ".")) / "NanoChonkerStation"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=RESERVES, nargs="?", default="desktop")
    parser.add_argument("--engine", type=Path, default=base / "engine/basalt-v0.11.0-windows-x64",
                        help="Engine directory containing bin and data")
    parser.add_argument("--model", type=Path, default=base / "weights/Mistral-5-Nano-Preview-MXFP4.basalt")
    parser.add_argument("--logs", type=Path, required=True, help="A new directory for this run")
    parser.add_argument("--dry-run", action="store_true", help="Print the command without starting Basalt")
    args = parser.parse_args()
    command = [
        str(args.engine / "bin/basalt-bench.exe"), "--model", str(args.model),
        "--gpu", "0", "--fixtures", str(args.engine / "data/bench/mistral5"),
        "-t", "conv,struct,prose", "-p", "16384,65536", "--seed", "1",
        "-o", "json", "--logs", str(args.logs), "--",
        "--max-context", "131072", "--spec", "4", "--max-running", "1",
        "--kv", "int8", "--kv-pool", "on", "--expert-cache", "auto",
        "--vram-reserve-mib", str(RESERVES[args.profile]), "--ram-reserve-mib", "2048",
        "--vision",
    ]
    if args.dry_run:
        print(subprocess.list2cmdline(command))
        return
    if not (Path(command[0]).is_file() and args.model.is_file()):
        parser.error("Run setup first or specify --engine and --model.")
    args.logs.mkdir(parents=True, exist_ok=False)
    subprocess.run(command, check=True)


if __name__ == "__main__":
    main()
