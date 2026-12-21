"""Usage: python examples/library.py path/to/library.dll"""
import ctypes
import pathlib
import sys

if len(sys.argv) != 2:
    raise SystemExit("Provide the shared library path.")

library = ctypes.CDLL(str(pathlib.Path(sys.argv[1]).resolve()))
library.rutter_add.argtypes = [ctypes.c_int64, ctypes.c_int64]
library.rutter_add.restype = ctypes.c_int64
library.rutter_positive.argtypes = [ctypes.c_int64]
library.rutter_positive.restype = ctypes.c_uint8
print(library.rutter_add(20, 22))
print(bool(library.rutter_positive(1)))
