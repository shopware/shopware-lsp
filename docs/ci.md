# Checking extensions in CI

`shopware-lsp check` reports the editor's findings in a CI job and exits with 1
when it finds an error. The examples below check a plugin on every pull or
merge request.

- [GitHub Actions](#github-actions)
- [GitLab CI/CD](#gitlab-cicd)
- [Bitbucket Pipelines](#bitbucket-pipelines)

They share the same steps:

1. **Create a Shopware project and put the plugin into `custom/plugins`.** In a
   checkout of the plugin alone, everything it uses from Shopware is unknown and
   reported as undefined.
2. **Install the server.** The `linux_amd64_musl` archive runs on every x64
   Linux image, including Alpine.
3. **Keep the index between runs.** `SHOPWARE_LSP_CACHE_DIR` moves it to a
   directory that the CI can cache. The index belongs to the absolute path of the
   project, so create the project at the same path in every run. A cache of an
   older server version is rebuilt.
4. **Run the check.** Errors fail the job. Use `--fail-on warning` to be stricter,
   or `--fail-on off` to only report.

Replace `MyPlugin`, the Shopware version and `x.y.z`, a
[release](https://github.com/shopware/shopware-lsp/releases) of the server. The
GitLab report needs a release after 0.4.1.

To check a whole project instead, skip the first step: run `composer install` in
the checkout and check `src custom/static-plugins`, or the directories you
maintain.

If the plugin already has findings, record them once in the same setup and commit
the file, so that only new ones fail the job:

```bash
shopware-lsp check --update-baseline custom/plugins/MyPlugin/src
```

This writes `.config/shopware-lsp-baseline.yaml` in the plugin. See the
[CLI reference](cli.md) for how it works.

Services and parameters are only judged with a compiled container. If your job
has a database, run `bin/console cache:warmup` before the check. See the
[CLI reference](cli.md) for the details.

## GitHub Actions

Findings become annotations in the pull request. GitHub shows at most 10 errors
and 10 warnings per step; the job log has all of them.

```yaml
# .github/workflows/shopware-lsp.yml
name: Shopware LSP
on:
  pull_request:
  push:
    branches: [main]

permissions:
  contents: read

jobs:
  check:
    runs-on: ubuntu-latest
    env:
      SHOPWARE_VERSION: 6.7.*
      SHOPWARE_LSP_VERSION: x.y.z
      SHOPWARE_LSP_CACHE_DIR: ${{ github.workspace }}/.shopware-lsp-cache
    steps:
      - name: Create a Shopware project
        run: composer create-project "shopware/production:$SHOPWARE_VERSION" shopware --no-interaction --no-scripts --ignore-platform-reqs
      - uses: actions/checkout@v7
        with:
          path: shopware/custom/plugins/MyPlugin
      - uses: actions/cache@v6
        with:
          path: .shopware-lsp-cache
          key: shopware-lsp-${{ env.SHOPWARE_LSP_VERSION }}
      - name: Install the Shopware language server
        run: |
          curl -fsSL -o /tmp/shopware-lsp.zip "https://github.com/shopware/shopware-lsp/releases/download/${SHOPWARE_LSP_VERSION}/shopware-lsp_${SHOPWARE_LSP_VERSION}_linux_amd64_musl.zip"
          sudo unzip -q -o /tmp/shopware-lsp.zip shopware-lsp -d /usr/local/bin
      - name: Check
        working-directory: shopware
        run: shopware-lsp check custom/plugins/MyPlugin/src
```

The plugin is checked out inside the project, and annotation paths are relative
to that checkout. This also works with
[`shopware/github-actions/setup-extension`](https://github.com/shopware/github-actions).

## GitLab CI/CD

`--format gitlab` writes a
[Code Quality report](https://docs.gitlab.com/ci/testing/code_quality/) to
standard output and the readable findings to standard error, so that they stay in
the job log. The merge request then shows which findings are new and which are
resolved. GitLab compares with the report of the target branch, so the job has to
run there too.

```yaml
# .gitlab-ci.yml
shopware-lsp:
  image: composer:2
  rules:
    - if: $CI_PIPELINE_SOURCE == "merge_request_event"
    - if: $CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH
  variables:
    SHOPWARE_VERSION: 6.7.*
    SHOPWARE_LSP_VERSION: x.y.z
    SHOPWARE_LSP_CACHE_DIR: $CI_PROJECT_DIR/.shopware-lsp-cache
  cache:
    key: shopware-lsp-$SHOPWARE_LSP_VERSION
    paths:
      - .shopware-lsp-cache
    when: always
  script:
    - composer create-project "shopware/production:$SHOPWARE_VERSION" /tmp/shopware --no-interaction --no-scripts --ignore-platform-reqs
    - mkdir -p /tmp/shopware/custom/plugins
    - cp -r "$CI_PROJECT_DIR" /tmp/shopware/custom/plugins/MyPlugin
    - curl -fsSL -o /tmp/shopware-lsp.zip "https://github.com/shopware/shopware-lsp/releases/download/${SHOPWARE_LSP_VERSION}/shopware-lsp_${SHOPWARE_LSP_VERSION}_linux_amd64_musl.zip"
    - unzip -q -o /tmp/shopware-lsp.zip shopware-lsp -d /usr/local/bin
    - cd /tmp/shopware
    - shopware-lsp check --format gitlab custom/plugins/MyPlugin/src > "$CI_PROJECT_DIR/gl-code-quality-report.json"
  artifacts:
    when: always
    reports:
      codequality: gl-code-quality-report.json
```

Paths in the report are relative to the repository, also for the copy in
`custom/plugins`: it is recognized by the Git remote in its `.git` directory, so
copy that too.

## Bitbucket Pipelines

The findings are in the log of the step, one per line, and errors fail it. There
is no Code Insights report yet.

```yaml
# bitbucket-pipelines.yml
image: composer:2

definitions:
  caches:
    shopware-lsp:
      key:
        files:
          - bitbucket-pipelines.yml
      path: .shopware-lsp-cache
  steps:
    - step: &shopware-lsp
        name: Shopware LSP
        caches:
          - shopware-lsp
        script:
          - export SHOPWARE_VERSION='6.7.*' SHOPWARE_LSP_VERSION=x.y.z
          - export SHOPWARE_LSP_CACHE_DIR="$BITBUCKET_CLONE_DIR/.shopware-lsp-cache"
          - composer create-project "shopware/production:$SHOPWARE_VERSION" /tmp/shopware --no-interaction --no-scripts --ignore-platform-reqs
          - mkdir -p /tmp/shopware/custom/plugins
          - cp -r "$BITBUCKET_CLONE_DIR" /tmp/shopware/custom/plugins/MyPlugin
          - curl -fsSL -o /tmp/shopware-lsp.zip "https://github.com/shopware/shopware-lsp/releases/download/${SHOPWARE_LSP_VERSION}/shopware-lsp_${SHOPWARE_LSP_VERSION}_linux_amd64_musl.zip"
          - unzip -q -o /tmp/shopware-lsp.zip shopware-lsp -d /usr/local/bin
          - cd /tmp/shopware
          - shopware-lsp check custom/plugins/MyPlugin/src

pipelines:
  pull-requests:
    '**':
      - step: *shopware-lsp
  branches:
    main:
      - step: *shopware-lsp
```

Bitbucket saves the cache after a successful step only, and clears it after a
week.
