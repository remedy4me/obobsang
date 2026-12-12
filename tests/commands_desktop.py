"""Exercise the command palette in a new disposable desktop profile."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory(prefix="obobsang-commands-") as profile:
    env = dict(os.environ, OBOBSANG_PROFILE=profile, OBOBSANG_TEST_COMMANDS="1")
    subprocess.run([Path(sys.argv[1]).resolve()], env=env, check=True, timeout=55)
