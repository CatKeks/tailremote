#!/usr/bin/env python3
"""Small CMake tar command smoke with a bzip2 fixture and path spaces."""
import argparse
import pathlib
import subprocess
import tarfile
import tempfile

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cmake", default="cmake")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="studio archive probe ") as td:
        root = pathlib.Path(td)
        source = root / "fixture source" / "mbedtls-3.6.4"
        source.mkdir(parents=True)
        content = b"cmake_minimum_required(VERSION 3.16)\n"
        (source / "CMakeLists.txt").write_bytes(content)
        (source / "file with spaces.txt").write_bytes(b"archive probe")
        archive = root / "verified archive.tar.bz2"
        with tarfile.open(archive, "w:bz2") as tar:
            tar.add(source, arcname=source.name)
        out = root / "extraction with spaces"
        out.mkdir()
        subprocess.run([args.cmake, "-E", "tar", "xjf", str(archive.resolve())],
                       cwd=out, check=True, timeout=15)
        assert (out / source.name / "CMakeLists.txt").read_bytes() == content
        assert (out / source.name / "file with spaces.txt").read_bytes() == b"archive probe"
    print("CMake tar bzip2 extraction smoke: PASS")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
