# dependency-map-mfe

Project › Dependency map, the Dependency map kit's screen (`kits/dependency-map/kit.json`, #1220).

What the project is, what it is made of and how it is built and deployed, read from the project's own repositories and documents through `studio-dependency-map` (`GET /cf/studio-dependency-map/v1/map?project_id=`):

- the summary: the first README's title and paragraph (and a design document's overview when the README is short), and the documents beside it;
- the overview: the project in a few lines (parts, how they are built and deployed, environments, infrastructure, links between repositories);
- per repository, its services, apps and libraries (each with its stack and what building it makes), and the charts, pipelines and compose files that deploy them;
- what is shared across the project: the CI definitions the pipelines include from elsewhere, and the infrastructure the parts need;
- a node's detail: how it is built and deployed, in sentences and with its files (manifest, Dockerfile; chart, values, pipeline, compose, shared CI definition), the environments its deployers name, the infrastructure it needs, what it depends on, what depends on it and what deploys it.

Selecting a node highlights its neighbours. Nothing is written.

```
npm run build && npm run preview   # port 3395
npm run test:unit
```
