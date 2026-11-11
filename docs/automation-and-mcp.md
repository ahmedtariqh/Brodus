# Automation and MCP

Brodus 0.2 uses one design model for the local browser editor, reusable output jobs, the command line, and MCP. Browser projects and MCP projects exchange the same schema-1 JSON. Use **Save project** and **Open** in the editor, and `project_import`, `project_get`, or `project_replace` over MCP. Browser autosave and MCP revisions have separate stores. Export or import the current revision when switching between them.

## Output jobs

In the browser, choose **Automation**, select a profile, then select **Preview job** or **Generate outputs**. Open and save portable JSON job definitions from this view. Browser-generated files can be downloaded individually. Use Node.js 20.3+ for complete directory releases and KiCad 9+ for Gerbers, drills, and independent KiCad DRC.

| Profile | Outputs |
| --- | --- |
| `review` | Project snapshot, netlist, checks, schematic and PCB SVG, BOM |
| `simulation` | SPICE deck and waveform CSV |
| `assembly` | BOM, footprint placement CSV, PCB SVG |
| `fabrication` | Brodus checks, KiCad PCB, KiCad DRC report, Gerbers, drill files, and fabrication BOM |
| `release` | Project, netlist, checks, BOM, placement, schematic and PCB SVG, and fabrication outputs |

Use `npm run job` from the extracted application directory.

```sh
npm run job -- --demo release --plan
npm run job -- --demo release rc-filter-release
npm run job -- --demo examples/assembly-variants.job.json rc-filter-assemblies
```

Replace `--demo` with an editor project JSON path for your own design. Choose a new output directory. A job can use `report` to record built-in findings, `errors` to block on errors, or `warnings` to block on warnings and errors. Fabrication always runs Brodus checks and KiCad DRC before it writes final outputs. Completed Node releases include a manifest with the source hash, job definition, checks, and per-file SHA-256 hashes. A preflight checks design readiness and expected outputs. The KiCad executable and export completion are verified during generation.

Variants can change component values and designate physical parts as DNP. BOM omits DNP parts, placement marks them as unpopulated, and simulation removes their electrical models. Board outputs retain the pads and copper. Placement coordinates use the footprint origin in millimeters from the board's top-left corner, positive Y down, and positive rotation clockwise. Adjust these conventions to the receiving assembly workflow.

## Start the MCP server

### Local stdio

Configure your client to launch the server directly so its stdout carries only MCP messages.

```toml
[mcp_servers.brodus]
command = "node"
args = ["/absolute/path/brodus/scripts/mcp.mjs", "--workspace", "/absolute/path/brodus-workspace"]
tool_timeout_sec = 240
```

This example uses Codex TOML. Other MCP clients use their own configuration format. Use an absolute Node executable path if the client's PATH does not include Node. The workspace directory stores all projects, historical revisions, and releases for this server instance. Back up that directory to preserve them.

### Streamable HTTP

The optional HTTP transport listens on IPv4 loopback and requires a bearer token supplied by environment variable.

```sh
export BRODUS_MCP_TOKEN="$(node -p 'require("node:crypto").randomBytes(32).toString("hex")')"
node scripts/mcp.mjs --workspace ./brodus-workspace --http-port 4174
```

Point a compatible client at `http://127.0.0.1:4174/mcp` and configure its `Authorization: Bearer …` header using the same environment variable. The server uses JSON responses, supports modern discovery and legacy initialization, and does not require HTTP sessions. It rejects requests carrying an Origin header. Remote clients require a private network route or an authenticated TLS proxy you operate. The bearer token grants access to the whole configured workspace. This release has one trust boundary per server and no per-project user accounts.

## Agent workflow

1. Call `catalog` or `tools/list` to discover the supported parts, formats, jobs, and operation schemas.
2. Use `project_create` for a blank or demo project, or `project_import` for existing project JSON.
3. Use `design_inspect` to read the schematic, PCB and nets. `design_check` accepts `"kicad": true` when you need an independent board check.
4. Call `changes_preview` with a `baseRevision` and one or more typed operations. Then submit the same batch to `changes_apply` after reviewing the impact. Object indices are zero-based and resolve in order against the state after each operation. Concurrent commits against the same revision cannot silently overwrite one another.
5. Call `design_simulate` for numeric samples or `design_export` for a single file. Call `job_plan`, then `job_run` with an explicit source revision to publish a local release.
6. Use `release_get` to retrieve the manifest and `artifact_read` to retrieve a file as base64. Read chunks using `nextOffset` until it is null. `project_restore` can copy an earlier revision into a new head without changing past releases.

A batch for the demo project's first revision could use the following arguments.

```json
{
  "projectId": "replace-with-the-project-id",
  "baseRevision": 1,
  "reason": "Update the RC filter and add procurement references",
  "operations": [
    { "op": "component_set", "id": "R1", "value": "2k" },
    { "op": "component_bulk_set", "kind": "J", "parameters": { "MPN": "EXAMPLE-2PIN" } }
  ]
}
```

Parameters are string fields. Set a parameter to null in an edit to remove it. BOM CSV includes the fields as columns. Local JavaScript scripts can import `applyEdits` from `src/edits.js` and `runOutputJob` from `src/node/output.js`. These are useful for CI jobs and repeatable scripts. MCP exposes typed design commands and fixed KiCad operations. Tool arguments cannot execute shell commands or name arbitrary host files.

## Altium automation coverage

| Workflow | Brodus 0.2 | Remaining scope |
| --- | --- | --- |
| Scripting and automation API | Programmatic JavaScript modules, CLI output jobs, typed MCP tools | Native Altium scripts and macros, plugin host, extension APIs for advanced CAD objects |
| Engineering change orders | Preview and apply transactional batches, compare revisions, restore prior revisions | Multi-sheet synchronization, external library update reconciliation, review UI with per-change selection |
| Parameter and BOM management | Per-component and bulk parameters, BOM CSV, variant values and population | ActiveBOM supplier availability, live pricing, approved part choices, lifecycle data |
| Output jobs | Configurable profiles, variant matrix, check gates, exports, and fabrication | Altium OutJob import, Draftsman, assembly documentation, publishing integrations, and broader manufacturing formats |
| Project release | Local immutable revision snapshots and releases, manifests, artifact retrieval | Connected workspace release, permissions, approvals, e-signatures, lifecycle and PLM/ERP integration |
| Rule and routing automation | Built-in checks and KiCad DRC, scripted board placement and tracks | Constraint manager, automated routing, length and impedance tuning, PDN and high-speed checks, panelization |
| Agent coverage | Current Brodus project, schematic, PCB, simulation and release workflows | New MCP tools for future CAD engines, models, and workspace features |

## Reference documentation

- [Altium scripting](https://www.altium.com/documentation/altium-designer/scripting)
- [Altium Output Jobs](https://www.altium.com/documentation/altium-designer/preparing-for-manufacture/output-jobs)
- [Altium Project Release](https://www.altium.com/documentation/altium-designer/preparing-for-manufacture/design-release)
- [Altium ActiveBOM](https://www.altium.com/documentation/altium-designer/activebom)
- [MCP 2026-07-28 protocol](https://modelcontextprotocol.io/specification/2026-07-28)
- [MCP 2025-11-25 protocol](https://modelcontextprotocol.io/specification/2025-11-25)
