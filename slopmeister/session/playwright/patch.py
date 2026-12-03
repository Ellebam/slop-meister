"""Keep the installed page tool from bringing the agent Chrome to the front on a Mac.

On a Mac, Chrome activates itself for a tab opened in the foreground and for a tab brought to
the front, so the operator's keystrokes land in Chrome. The page tool tracks its current tab
itself, so the patched tool opens the tab in the background and selects a tab without raising it.
"""

from pathlib import Path
import sys

BUNDLE = "node_modules/playwright-core/lib/coreBundle.js"
# The pinned texts of @playwright/cli 0.1.25. A version change must check them again.
REPLACEMENTS = (
    (
        '"Target.createTarget", { url: "about:blank", browserContextId: this._browserContextId }',
        '"Target.createTarget", { url: "about:blank", browserContextId: this._browserContextId,'
        " background: true }",
    ),
    (
        "throw new Error(`Tab ${index} not found`);\n        await tab2.page.bringToFront();\n",
        "throw new Error(`Tab ${index} not found`);\n",
    ),
)


def patch(prefix: Path, platform: str = sys.platform) -> None:
    if platform != "darwin":
        return
    bundle = prefix / BUNDLE
    text = bundle.read_text()
    for old, new in REPLACEMENTS:
        if text.count(old) != 1:
            raise SystemExit(
                f"BROWSER_PATCH_FAILED: {bundle} no longer holds the pinned tab code once, "
                "so check slopmeister/session/playwright/patch.py against the new version"
            )
        text = text.replace(old, new)
    bundle.write_text(text)


if __name__ == "__main__":
    patch(Path(sys.argv[1]))
