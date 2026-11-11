# Brodus 0.4 release verification

| Check | Result |
| --- | --- |
| Automated suite | 33 passed. Coverage includes legacy design and automation behavior, reusable modules, custom devices, ZIP input, cost arithmetic, agent fallback, routing, and MCP. |
| Complete project intake | The packaged KiCad Arduino Uno example retained the original archive and produced board DRC, schematic ERC, and XML netlist artifacts. A separate archive fixture checked editable Brodus project extraction, compatible library entries, and unsafe ZIP path rejection. |
| Native device | A four-pin custom through-hole device exported to KiCad and passed the independent board check. |
| Advanced routing | The constrained RC board required a layer change. The complete result had three vias and zero unrouted pairs. KiCad 9.0.2 reported zero DRC violations and zero unconnected items. The trace optimization test retained connectivity and reduced length. |
| Pricing | Tests covered price breaks, MOQ and multiples, currency, incomplete subtotals, supplier response parsing, and a live local mock agent bridge. No real supplier account or Agent Reach installation was used. |
| MCP | Modern and legacy stdio and Streamable HTTP passed. The workflow exercised device creation, reuse preview and apply, BOM cost, and review-gated routing. |
| Browser | The standalone bundle parses and includes Library and BOM Cost. Interactive desktop and phone checks remain outstanding. |
| Vendor conversion | Native Altium project and library files are preserved. End-to-end conversion from a real binary Altium PCB, schematic, or library fixture was not verified. |
