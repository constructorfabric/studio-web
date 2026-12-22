# @constructor-studio/project-product-shared

The project-product kit's code that other packages read. It is no
micro-frontend: each importer bundles what it takes.

## How a product is assembled

The Project product kit's Product page (its assembly panel) and the Gears
matcher kit's screens (Gear match and Organization › Gears matcher) read and
write the same studio-product routes (ADR-0072, ADR-0074), so their client
sits in this kit's package, which the Gears matcher kit requires:
`@constructor-studio/project-product-shared/assembly` (`AssemblyApiService`:
a project's strategy and the organization's default, and the gear matches,
with their decisions and answers) and its DTOs, `…/assembly/types`. Neither
kit's MFE imports the other's. Each realm registers the service itself; the
reads land in the one query cache the host shares. What each kit draws from
them (the proposals, the report's grids) stays its own.
