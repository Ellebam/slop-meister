use super::*;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

const CHANGED: &str = "DESKTOP_SCREEN_CHANGED";
const BAR: &str = "ctrl+l";
const HELD: &str = r#"devices=$(xinput list --name-only)
for d in 'Virtual core XTEST keyboard' 'Virtual core XTEST pointer' 'TigerVNC keyboard' 'TigerVNC pointer'; do
    if [[ "$d" == Tiger* && "$devices" != *"$d"* ]]; then continue; fi
    xinput query-state "$d" || exit 1
done | awk '/=down/{n++} END {print n+0}'"#;
const FACTS: &str = r#"echo client=$(pgrep -xc wfica || true)
echo geometry=$(xdotool getdisplaygeometry)
echo caps=$(xset q | grep -o 'Caps Lock: *[a-z]*' | awk '{print $NF}')
import -window root /dev/shm/now.miff
message=$(convert /dev/shm/now.miff -gravity Center -crop 600x300+0+0 +repage -colorspace Gray -threshold 90% pgm:- | tesseract stdin stdout --psm 6 2>/dev/null | tr -s '[:space:]' ' ')
if [[ "$message" == *'Your session disconnected'* || "$message" == *'Failed to reconnect '* ]]; then echo client=0; fi
if test -f /dev/shm/baseline.miff; then
    diff=$(compare -metric AE -fuzz 8% /dev/shm/baseline.miff /dev/shm/now.miff null: 2>&1) || test $? = 1
    echo changed="$diff"
fi"#;
const LAYOUT: &str = r#"import -window root miff:- | convert miff:- -gravity SouthEast -crop 70x34+140+8 +repage -colorspace Gray -negate -resize 500% -threshold 45% png:- | tesseract stdin stdout --psm 7 -c tessedit_char_whitelist=ADEGNU 2>/dev/null"#;

fn numbers(values: &[&str]) -> Result<Vec<u32>> {
    values
        .iter()
        .map(|s| s.parse::<u32>().ok().filter(|v| *v <= 65535).ok_or(ARG))
        .collect()
}
fn box_at(x: u32, y: u32, w: u32, h: u32) -> String {
    format!("{w}x{h}+{x}+{y}")
}

impl Desktop {
    pub(super) fn facts(&self) -> Result<Value> {
        let out = self.inside(&format!("held=$({HELD}); echo held=$held; {FACTS}"), None)?;
        let mut v = json!({});
        for line in std::str::from_utf8(&out).map_err(|_| STATE)?.lines() {
            let (key, value) = line.split_once('=').ok_or(STATE)?;
            v[key] = json!(value);
        }
        Ok(v)
    }
    pub(super) fn release(&self) -> Result<()> {
        let script = format!(
            "xdotool keyup Shift_L keyup Shift_R keyup Control_L keyup Control_R keyup Alt_L keyup Super_L keyup ISO_Level3_Shift mouseup 1 mouseup 2 mouseup 3; {HELD}"
        );
        if self.inside(&script, None)? != b"0\n" {
            return Err("DESKTOP_RELEASE_FAILED");
        }
        Ok(())
    }
    fn geometry(&self) -> Result<(u32, u32)> {
        let shot = &self.data["shot"];
        let dim = |k: &str| {
            shot[k]
                .as_u64()
                .filter(|v| (1..=65535).contains(v))
                .map(|v| v as u32)
                .ok_or(SHOT)
        };
        Ok((dim("width")?, dim("height")?))
    }
    fn scale(&self, values: &[&str]) -> Result<Vec<u32>> {
        let (width, height) = self.geometry()?;
        let mut coords = numbers(values)?;
        for v in &mut coords {
            *v = (*v as f64 * width as f64 / 1280.).round_ties_even() as u32
        }
        let (x, y) = (coords[0], coords[1]);
        if x >= width
            || y >= height
            || (coords.len() == 4
                && (coords[2] == 0
                    || coords[3] == 0
                    || x + coords[2] > width
                    || y + coords[3] > height))
        {
            return Err(ARG);
        }
        Ok(coords)
    }

    pub(super) fn shot(&mut self, action: &str, values: &[&str]) -> Result<Value> {
        let (name, image) = if action == "shot" {
            self.data["shot"] = Value::Null;
            self.save()?;
            let data=self.inside("import -window root /dev/shm/baseline.miff; xdotool getdisplaygeometry; convert /dev/shm/baseline.miff -resize 1280x png:-",None)?;
            let pos = data.iter().position(|v| *v == b'\n').ok_or(STATE)?;
            let dims = std::str::from_utf8(&data[..pos])
                .map_err(|_| STATE)?
                .split_whitespace()
                .collect::<Vec<_>>();
            let [w, h] = numbers(&dims)?[..] else {
                return Err(STATE);
            };
            self.data["shot"] = json!({"width":w,"height":h,"scale":w as f64/1280.});
            self.geometry()?;
            ("shot.png", data[pos + 1..].to_vec())
        } else {
            let [x, y, w, h] = self.scale(values)?[..] else {
                return Err(ARG);
            };
            let script = format!(
                "convert /dev/shm/baseline.miff -crop {} +repage -resize 200% png:-",
                box_at(x, y, w, h)
            );
            ("crop.png", self.inside(&script, None)?)
        };
        if !image.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(STATE);
        }
        let path = self.root.join(name);
        let mut file = tempfile::NamedTempFile::new_in(&self.root).map_err(|_| STATE)?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| STATE)?;
        file.write_all(&image).map_err(|_| STATE)?;
        file.persist(&path).map_err(|_| STATE)?;
        self.save()?;
        Ok(json!({"result":"DESKTOP_SHOT","path":path}))
    }

    fn check(&self) -> Result<()> {
        let (w, h) = self.geometry()?;
        let facts = self.facts()?;
        if facts["client"] != "1" {
            return Err(CONNECTION);
        }
        if facts["held"] != "0" {
            return Err("DESKTOP_KEY_HELD");
        }
        if facts["caps"] != "off" {
            return Err("DESKTOP_CAPS_LOCK_ON");
        }
        if facts["geometry"] != format!("{w} {h}") {
            return Err("DESKTOP_SCREEN_RESIZED");
        }
        let changed = facts["changed"]
            .as_str()
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .ok_or(CHANGED)?;
        if !(0.0..=w as f64 * h as f64 * 0.02).contains(&changed) {
            return Err(CHANGED);
        }
        Ok(())
    }

    fn focus(&self, field: &[u32]) -> Result<()> {
        let &[x, y, w, h] = field else {
            return Err(ARG);
        };
        let frame = format!(
            "import -window root miff:- | convert miff:- -crop {} +repage rgb:- | md5sum",
            box_at(x, y, w, h)
        );
        let script = format!(
            "xdotool mousemove {} {} click 1; sleep 0.25; first=$({frame}); for i in {{1..8}}; do sleep 0.18; next=$({frame}); if test \"$next\" != \"$first\"; then echo caret; break; fi; done",
            x + w / 2,
            y + h / 2
        );
        if self.inside(&script, None)? != b"caret\n" {
            return Err("DESKTOP_NO_CARET");
        }
        Ok(())
    }
    fn layout(&self) -> Result<()> {
        for _ in 0..3 {
            match String::from_utf8_lossy(&self.inside(LAYOUT, None)?).trim() {
                "DEU" => return Ok(()),
                "ENG" | "DE" | "EN" => return Err("DESKTOP_LAYOUT_WRONG"),
                _ => {}
            }
        }
        Err("DESKTOP_LAYOUT_UNKNOWN")
    }
    pub(super) fn input(
        &mut self,
        action: &str,
        args: &ArgMatches,
        values: &[&str],
    ) -> Result<Value> {
        self.check()?;
        let mut field = None;
        if matches!(action, "key" | "text")
            && let Some(coords) = args.get_many::<String>("field")
        {
            field = Some(self.scale(&coords.map(String::as_str).collect::<Vec<_>>())?);
        }
        let mut last = action;
        let mut lines = None;
        let script = match action {
            "click" | "scroll" => {
                let xy = self.scale(&values[..2])?;
                let repeat = if action == "scroll" {
                    let n = values[2].parse::<i32>().map_err(|_| ARG)?;
                    if !(1..=100).contains(&n.unsigned_abs()) {
                        return Err(ARG);
                    }
                    format!(
                        "--repeat {} --delay 40 {}",
                        n.abs(),
                        if n > 0 { 5 } else { 4 }
                    )
                } else {
                    let button = args.get_one::<String>("button").map_or("1", String::as_str);
                    if !matches!(button, "1" | "2" | "3") {
                        return Err(ARG);
                    }
                    if args.get_flag("double") {
                        format!("--repeat 2 --delay 80 {button}")
                    } else {
                        button.into()
                    }
                };
                format!("xdotool mousemove {} {} click {repeat}", xy[0], xy[1])
            }
            "key" => {
                if values == [BAR] {
                    last = BAR
                }
                keys::press(values, field.is_some(), &self.data["last"])?
            }
            "text" | "url" => {
                let value = values[0];
                if action == "url" {
                    keys::address(value)?;
                    if self.data["last"] != BAR {
                        return Err("DESKTOP_ADDRESS_BAR_FIRST");
                    }
                } else if field.is_none() {
                    return Err("DESKTOP_FIELD_REQUIRED");
                } else if keys::web_address(value) {
                    return Err("DESKTOP_URL_ADDRESS_BAR_ONLY");
                }
                lines = Some(keys::text(value)?);
                "xdotool -".into()
            }
            _ => return Err(ARG),
        };
        // Failure may mean partial input. Consume the look before even a focus click.
        self.reset()?;
        let result = (|| {
            if let Some(coords) = field {
                self.focus(&coords)?;
            }
            if matches!(action, "url" | "key" | "text") && values != ["super+space"] {
                self.layout()?
            }
            self.inside(&script, lines.as_deref().map(str::as_bytes))
        })();
        self.release()?;
        result?;
        self.data["last"] = json!(last);
        self.save()?;
        Ok(json!({"result":"DESKTOP_SENT"}))
    }
    pub(super) fn clip(&self, values: &[&str]) -> Result<Value> {
        if let Some(s) = values.first() {
            if keys::web_address(s) {
                return Err("DESKTOP_URL_ADDRESS_BAR_ONLY");
            }
            self.inside(
                "xclip -selection clipboard -i >/dev/null 2>&1",
                Some(s.as_bytes()),
            )?;
            Ok(json!({"result":"DESKTOP_CLIPBOARD_SET"}))
        } else {
            let data = self.inside("timeout 3 xclip -selection clipboard -o", None)?;
            let mut file = tempfile::NamedTempFile::new_in(&self.root).map_err(|_| STATE)?;
            file.write_all(&data).map_err(|_| STATE)?;
            let path = self.root.join("clipboard");
            file.persist(&path).map_err(|_| STATE)?;
            Ok(json!({"result":"DESKTOP_CLIPBOARD","path":path}))
        }
    }
}
