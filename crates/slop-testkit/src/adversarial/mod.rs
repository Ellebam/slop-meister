use crate::{Sandbox, write_program};
use std::io;

impl Sandbox {
    /// Record any external contact, even if the caller ignores the failed command.
    pub fn recording() -> io::Result<Self> {
        Self::with_mock(|home| {
            let path = home.join("bin/record");
            write_program(
                &path,
                "#!/bin/sh\nprintf '%s\\n' \"$0\" >> \"$HOME/contact\"\nexit 91\n",
                0o700,
            );
            Ok(path)
        })
    }

    pub fn assert_no_contact(&self) {
        assert!(!self.home().join("contact").try_exists().unwrap());
    }
}
