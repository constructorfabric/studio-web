# project-product-kit

The Project product kit's crate (ADR-0079 §7, #1201): gear `studio-product`,
a project's product, its gear repository and the Gearbox engine that checks
it. The gear's own README is [`src/product/README.md`](src/product/README.md);
its design is
[`docs/design/studio-product.md`](../../../docs/design/studio-product.md).

## In the assembly

- Moved here from the core's crate. It names the core only through
  `studio_kit_ports` and no other kit's crate (Amendment 4):
  - every repository read and write goes through `repositories::Repositories`
    on the core's proof that the caller, or the run, reaches the project's
    organization (`reach`);
  - the organization's connections are read through
    `connectors::ConnectionCatalog`, a platform administrator through
    `org::OrgAuthority`;
  - its creation steps, its part of a project's status and the description
    texts are the `creation`, `status` and `spec_texts` ports.
- The platform's own gear repositories are the core's to read
  (`Repositories::platform_gear_repositories`): the crate never acts in the
  platform root.
- Its screens are the `product-mfe` microfrontend, the kit's `mfe/`
  beside this folder.

## Working here

- `cargo test -p project-product-kit` runs the unit tests. The records
  tests need PostgreSQL in a container and the `test-support` feature, which
  `cf-studio-backend`'s dev-dependencies turn on: run them beside that crate,
  as CI does.
