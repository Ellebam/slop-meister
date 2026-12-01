# Example runbook

A fictional pattern note. Replace it with reference you reuse across fields.

When a service rejects a new certificate, compare the certificate chain the service sends with the chain the client trusts. Run `openssl s_client -connect <host>:443 -showcerts` and expect the full chain up to a trusted root.
