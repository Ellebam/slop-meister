"""Build and run the in-device node reader that the Authenticator account page needs.

The account page redraws its countdown twice a second, so the system dump tool never sees the
idle second it waits for. This reader asks the same accessibility service for the active window
without that wait. It is compiled on the emulator host for each run, copied into the device,
run once and deleted, so no build output stays in Git or on either host.
"""

DEX = "/data/local/tmp/slopmeister-authenticator-nodes.dex"
RUN = f"CLASSPATH=/system/framework/uiautomator.jar:{DEX} app_process / Nodes"
# The script reads the Java source on standard input and gets the adb path as its argument.
# It builds in an owner-only temporary directory, which it removes whatever happens.
BUILD = r"""set -eu
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/Nodes.java"
java -m jdk.compiler/com.sun.tools.javac.Main --release 11 -d "$work" "$work/Nodes.java"
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
d8=$(ls -d "$sdk"/build-tools/*/d8 | sort -V | tail -n 1)
"$d8" --min-api 34 --output "$work" "$work"/Nodes*.class
"$1" -s emulator-5554 push "$work/classes.dex" DEX_PATH
""".replace("DEX_PATH", DEX)

SOURCE = """import java.lang.reflect.Method;

/**
 * Print the active window's nodes in the dump tool's format without its idle wait, because the
 * Authenticator account page redraws its countdown and never goes idle. Android classes are
 * reached by reflection, so the reader builds with a plain JDK and the SDK's d8.
 */
public class Nodes {
    public static void main(String[] args) throws Exception {
        Class<?> shell = Class.forName("com.android.uiautomator.core.UiAutomationShellWrapper");
        Object wrapper = shell.getConstructor().newInstance();
        shell.getMethod("connect").invoke(wrapper);
        try {
            Object automation = shell.getMethod("getUiAutomation").invoke(wrapper);
            Method active = automation.getClass().getMethod("getRootInActiveWindow");
            Object root = null;
            for (int tries = 0; tries < 20 && root == null; tries++) {
                root = active.invoke(automation);
                if (root == null) Thread.sleep(250);
            }
            StringBuilder out = new StringBuilder("<?xml version='1.0' ?><hierarchy>");
            if (root != null) walk(root, out);
            System.out.print(out.append("</hierarchy>"));
        } finally {
            shell.getMethod("disconnect").invoke(wrapper);
        }
    }

    static void walk(Object node, StringBuilder out) throws Exception {
        Class<?> type = node.getClass();
        Object rect = Class.forName("android.graphics.Rect").getConstructor().newInstance();
        type.getMethod("getBoundsInScreen", rect.getClass()).invoke(node, rect);
        Class<?> r = rect.getClass();
        Object id = type.getMethod("getViewIdResourceName").invoke(node);
        out.append("<node resource-id=\\"").append(attr(id))
            .append("\\" text=\\"").append(attr(type.getMethod("getText").invoke(node)))
            .append("\\" package=\\"").append(attr(type.getMethod("getPackageName").invoke(node)))
            .append("\\" bounds=\\"[").append(r.getField("left").get(rect)).append(',')
            .append(r.getField("top").get(rect)).append("][").append(r.getField("right").get(rect))
            .append(',').append(r.getField("bottom").get(rect)).append("]\\">");
        int count = (Integer) type.getMethod("getChildCount").invoke(node);
        for (int i = 0; i < count; i++) {
            Object child = type.getMethod("getChild", int.class).invoke(node, i);
            if (child != null) walk(child, out);
        }
        out.append("</node>");
    }

    static String attr(Object value) {
        if (value == null) return "";
        StringBuilder out = new StringBuilder();
        for (char c : value.toString().toCharArray()) {
            switch (c) {
                case '&': out.append("&amp;"); break;
                case '<': out.append("&lt;"); break;
                case '>': out.append("&gt;"); break;
                case '"': out.append("&quot;"); break;
                case '\\n': out.append("&#10;"); break;
                default: if (c >= 0x20) out.append(c);
            }
        }
        return out.toString();
    }
}
"""
