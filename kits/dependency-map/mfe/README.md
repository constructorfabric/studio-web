# dependency-map-mfe

Project › Dependency map, the Dependency map kit's screen (`kits/dependency-map/kit.json`, #1220).

What the project is, what it is made of and how it is built and deployed, read from the project's own repositories and documents through `studio-dependency-map` (`GET /cf/studio-dependency-map/v1/map?project_id=`):

- the summary: the first README's title and paragraph, and the documents beside it;
- per repository, its services, apps and libraries (each with its stack), and the charts, pipelines and compose files that deploy them;
- a node's detail: how it is built (manifest, Dockerfile) and deployed (chart, values, pipeline, compose) with its files, the environments its deployers name, what it depends on, what depends on it and what deploys it.

Selecting a node highlights its neighbours. Nothing is written.

```
npm run build && npm run preview   # port 3395
npm run test:unit
```
