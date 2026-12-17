use crate::Sandbox;
use std::os::unix::fs::PermissionsExt;
use std::{fs, io};

impl Sandbox {
    /// Record any external contact, even if the caller ignores the failed command.
    pub fn recording() -> io::Result<Self> {
        Self::with_mock(|home| {
            let path = home.join("bin/record");
            fs::write(
                &path,
                "#!/bin/sh\nprintf '%s\\n' \"$0\" >> \"$HOME/contact\"\nexit 91\n",
            )?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
            Ok(path)
        })
    }

    pub fn assert_no_contact(&self) {
        assert!(!self.home().join("contact").try_exists().unwrap());
    }
}
