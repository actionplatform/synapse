# Tutorial: import a pipeline

Run a GitHub Actions workflow or a declarative Jenkinsfile on your machines. Scripted Jenkinsfiles (`node { }`) are not supported.

> Imported pipelines download actions, tools and images written by other people and run them on your machines without a sandbox. Read the preview before you accept it, and do not run pipelines from pull requests you do not trust. See [Security](security.md#actions-of-other-people).

## What the machines need

`git` for the checkout and actions; on Windows, [Git for Windows](https://git-scm.com/download/win). Docker for `container`, `services` and Docker actions. Every program that a step calls. Details are in [What a node needs](workflows.md#what-a-node-needs).

## From the command line

1. Set the server and the token:

   ```bash
   export SYNAPSE_SERVER=http://192.168.1.10:7878
   export SYNAPSE_TOKEN=syn_admin_...
   ```

2. Preview. When something is left out or downloaded, the command prints the list and stops:

   ```bash
   synapse workflow --repository owner/name --ref main .github/workflows/ci.yml
   ```

3. Read the list, then run it:

   ```bash
   synapse workflow --repository owner/name --ref main --accept .github/workflows/ci.yml
   ```

A Jenkinsfile works the same way. Give inputs or parameters with `--input NAME=VALUE`:

```bash
synapse workflow --repository owner/name --input TARGET=release --accept Jenkinsfile
```

## From the dashboard

1. Open **Workflows**.
2. Paste the file or press **Open file**.
3. If the pipeline needs the code, fill the field beside **Run workflow** with `owner/name#branch`.
4. Open the line that says what works differently, then agree and press **Run workflow**.

## From an assistant

With the [MCP server](tutorial-connect-assistant.md), ask: "Import `.github/workflows/ci.yml` of `owner/name`, show me what is left out, and run it only after I agree." The assistant uses `workflows_import`: the first call previews and runs nothing, the second one with `approved` runs it.

## What does not carry over

`secrets`, `vars` and `github.token` are empty, `actions/cache` does nothing and artifact actions are not supported. The full tables are in [Workflows](workflows.md#github-actions-and-jenkins).
