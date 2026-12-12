"""Exercise workspace controls at the minimum, initial and larger window sizes."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

for size in ("compact", "normal", "wide"):
    with tempfile.TemporaryDirectory(prefix="obobsang-layout-") as folder:
        env = {key: value for key, value in os.environ.items() if not key.startswith("OBOBSANG_TEST_")}
        env.update(XDG_DATA_HOME=folder, XDG_CONFIG_HOME=folder, XDG_CACHE_HOME=folder,
                   OBOBSANG_PROFILE=str(Path(folder) / "guard"), OBOBSANG_TEST_WORKSPACE_UI=size)
        result = subprocess.run([Path(sys.argv[1]).resolve()], env=env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=65)
        if result.returncode or "desktop smoke passed" not in result.stdout:
            raise RuntimeError(f"{size} layout failed\n{result.stdout}")
        print(f"Workspace menus and wrapping titles passed at {size} size", flush=True)
