# Security Policy

## Reporting a Vulnerability

Because **oxpage** parses untrusted binary and XML document inputs (ZIP/OOXML, OLE2/CFBF, EMF/WMF, OpenType fonts), security issues such as denial-of-service (decompression bombs, unbounded allocations, algorithmic complexity), parser panics, or infinite loops are treated with high priority.

Please report suspected security vulnerabilities privately to the maintainers rather than opening a public issue. Include a minimal reproduction file or test case and expected vs. actual behavior.
