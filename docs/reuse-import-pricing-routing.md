# Brodus 0.4 reuse, imports, pricing and routing

## Create and reuse designs

Open **Library** from the workbench. Enter a name and select components under **Capture from this design**. Save a snippet to reuse a circuit selection. Save a module to also record its boundary ports. Brodus preserves internal wiring, needed junctions, and any selected copper that still belongs to a connected net in the captured block. Clear **Include internal PCB routing** to reuse schematic and footprint placement without the tracks.

Select **Place** on a card, then tap or click the schematic. Brodus assigns fresh reference designators, maps module ports, and searches for a clear PCB placement near the proposed origin. The editor adds the block as one undoable edit. If the board has no suitable space, enlarge it or reuse a smaller block. Modules are flat reusable blocks with named port metadata. Each placement is an independent copy.

To create a device, enter a name, a one-letter reference prefix, and one pin name per line. Pick a through-hole DIP, single-row header, or symbol-only preset. Pin numbering follows the entered list. The editable device supports 1–32 pins and circular plated pads. The MCP device tool also accepts explicit pad positions, diameters, and drill sizes. Custom symbols and footprints are retained in the project when placed. Device library definitions do not supply a SPICE model.

The browser library is stored on that browser. Use **Export library JSON** to back it up or share it. The MCP library has its own workspace store and accepts the same portable pack.

## Import complete project packages and libraries

Run `npm start` with Node.js 20.3+. Native checks and conversions use KiCad. Project ZIP extraction uses Python 3. In **Integrations**, open or drop a ZIP containing the project descriptor, schematic sheets, PCB, local symbol and footprint libraries, and other related files.

| Input | Result |
| --- | --- |
| Brodus project JSON or project ZIP | A single Brodus project in a ZIP can be opened as a fully editable design. Include a library pack to bring reusable entries along. |
| KiCad project ZIP | Preserves the complete original archive and directory structure. Brodus discovers native boards and schematic roots and can run DRC, ERC, and netlist output against the extracted files. |
| KiCad symbol or footprint library | Imports compatible single-unit symbols or round through-hole footprints as editable devices. For a package, matching symbol footprint references can bind compatible pads. The native source and index remain available through the server import. |
| Altium project ZIP | Preserves project, schematic, PCB, and library files. Brodus attempts PCB conversion through KiCad. The original archive retains data for the native editor. |
| Altium SchLib, PcbLib, and IntLib | Preserved as native files. Their proprietary definitions are not converted into editable Brodus devices in this release. |

ZIP intake rejects unsafe paths, symlinks, and excessive archives. The limit is 8 MiB uploaded, 80 MiB expanded, and 1,000 entries. Automatic analysis covers up to eight KiCad boards, eight schematic roots, and four Altium PCBs. Use an archive that includes the project files and local dependencies. System-installed or external libraries still require their normal native editor configuration.

For a single package or recurring inbox intake:

```sh
npm run import -- ./project.zip ./imported-project
npm run import:watch -- ./inbox ./converted
```

## Calculate a BOM estimate

Select a footprint in the editor and fill **Manufacturer part number** and, when available, **Manufacturer**. In **BOM cost**, enter the production quantity, ISO currency, and any DNP references. Brodus groups demand by exact manufacturer part number and manufacturer. It evaluates quantity price breaks, order multiples, minimum orders, and available stock when supplied. It may buy a larger quantity if the total price is lower.

Missing MPNs or quotes remain explicit unpriced rows. The subtotal covers the priced rows in one currency. It excludes tax, freight, exchange rates, and any unquoted parts. Source links and quote timestamps appear with each priced line. Download the itemized CSV from the results.

### Live prices and Agent Reach

Set `BRODUS_MOUSER_KEY` on the server for the Mouser Search API. Brodus looks up unmatched exact MPNs and filters the returned prices by currency and, when supplied, manufacturer. Restart the server after configuration. In the browser, **Refresh provider prices** appears when a provider is configured.

For a fallback, configure `BRODUS_AGENT_QUOTES_URL` and optionally `BRODUS_AGENT_QUOTES_TOKEN` for an agent bridge that can obtain public supplier quotes. Enable the checkbox for that request. The bridge receives only the requested currency, unmatched MPNs, manufacturers, and required quantities. It returns sourced quotes in the schema below. Use the supplier's API when available. An operator-managed agent can use Agent Reach to read allowed public product pages, verify exact part identity and price tiers, and supply the same response. Brodus does not provision Agent Reach, bypass site restrictions, or infer a price from a page that did not provide one.

A bridge receives `{"currency":"USD","parts":[{"mpn":"EXAMPLE-01","manufacturer":"Example","required":10}]}` and returns `{"quotes":[...]}`. The **Imported or agent quotes** field accepts the inner quote array, so agents can also retrieve demand through MCP and pass back sourced quotes without running an HTTP bridge.

```json
[
  {
    "mpn": "EXAMPLE-01",
    "manufacturer": "Example",
    "supplier": "Example supplier",
    "currency": "USD",
    "url": "https://example.com/part",
    "observedAt": "2026-11-09T12:00:00Z",
    "minOrder": 1,
    "multiple": 1,
    "available": 100,
    "breaks": [{"quantity": 1, "price": "0.12"}, {"quantity": 10, "price": "0.09"}]
  }
]
```

## Advanced routing

On **PCB layout**, open **Cowork**, then select **Preview unrouted nets**. Leave the optional pad fields blank for a batch of up to 12 pending connections. Enter two pad IDs for a single-net route. Choose the preferred layer and width using the board's routing controls. The router first searches within either allowed layer and, when needed, searches across two layers with a per-connection via budget of 0–3. It checks board-edge, width, copper clearance, pad and via obstacles, layer restrictions, and keepouts.

Select an existing trace and choose **Shorten selected trace** to preview a shorter replacement. The proposal must retain its endpoints, width, and connectivity. Review any draft on the canvas before applying. Large designs may need several passes. This router covers two-layer rectangular designs. Push-and-shove, differential-pair tuning, controlled impedance, arbitrary stackups, and global rip-up and reroute remain outside this release.

## Agent interface

The MCP example uses the Brodus server name and points to the new folder. Existing CopperLab project files keep schema compatibility and the `.copperlab.json` suffix. The new tools include `reuse_library`, `reuse_capture`, `reuse_device`, `reuse_import`, `reuse_insert`, `bom_demand`, `bom_cost`, and `cowork_optimize_track`. `reuse_insert` accepts a base revision and supports preview before applying. Review-gated routing and import tools from the previous release remain available.

## References

- [Altium design reuse and snippets](https://www.altium.com/documentation/altium-designer/schematic/design-reuse/snippets)
- [Altium design interchange](https://www.altium.com/documentation/altium-designer/design-tools-interfacing)
- [KiCad CLI](https://docs.kicad.org/10.0/en/cli/cli.html)
- [Mouser Search API](https://www.mouser.com/api-search/)
- [Agent Reach usage and upstream tools](https://github.com/Panniantong/Agent-Reach/blob/main/llms.txt)
