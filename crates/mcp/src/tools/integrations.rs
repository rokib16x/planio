//! Integrations tools: docs (list, read, create, update), intake forms and
//! their submissions, and webhook deliveries (workspace admins). Like every
//! tool they run GraphQL as the caller, so the API's privacy and role rules
//! apply (private projects' docs and forms stay hidden from non-members).

use std::collections::HashMap;

use rmcp::{
    handler::server::{common::Extension, wrapper::Parameters},
    schemars::{self, JsonSchema},
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ToolResult, done, request_id, s};
use crate::{PlanioMcp, Principal};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListDocsParams {
    /// List this project's docs. Omit for the workspace's own docs.
    pub project_id: Option<String>,
    /// Workspace (optional when you belong to one workspace, or with project_id).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DocIdParams {
    /// Doc id (from `list_docs`).
    pub doc_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateDocParams {
    pub title: String,
    /// Markdown body (`@Name` mentions a teammate).
    pub markdown: Option<String>,
    /// Put the doc in this project (omit for a workspace doc).
    pub project_id: Option<String>,
    /// Nest it under this doc.
    pub parent_id: Option<String>,
    /// Workspace (optional when you belong to one workspace, or with project_id).
    pub workspace_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateDocParams {
    pub doc_id: String,
    pub title: Option<String>,
    /// The new Markdown body (replaces the whole body).
    pub markdown: Option<String>,
    /// Append this Markdown to the end instead of replacing.
    pub append_markdown: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ProjectIdParams {
    pub project_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SubmissionsParams {
    /// Form id (from `list_forms`).
    pub form_id: String,
    /// Most recent first; default 20, max 200.
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeliveriesParams {
    /// Workspace (optional when you belong to one workspace).
    pub workspace_id: Option<String>,
    /// Only this webhook's deliveries.
    pub webhook_id: Option<String>,
    /// Only `pending`, `succeeded` or `failed` ones.
    pub status: Option<String>,
    /// Default 20, max 100.
    pub limit: Option<u32>,
}

const DOC_FIELDS: &str = "id workspaceId projectId parentId title version updatedBy updatedAt";

impl PlanioMcp {
    /// The workspace of a project the caller may see.
    async fn project_ws(&self, c: &Principal, project_id: &str) -> Result<String, String> {
        Ok(self.project(c, project_id).await?.0)
    }

    async fn teammate_names(
        &self,
        c: &Principal,
        ws: &str,
    ) -> Result<HashMap<String, String>, String> {
        Ok(self
            .people(c, ws)
            .await?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect())
    }

    async fn doc_json(
        &self,
        c: &Principal,
        doc_id: &str,
        with_body: bool,
    ) -> Result<Value, String> {
        let d = self
            .gql(
                c,
                &format!("query($id: ID!) {{ doc(id: $id) {{ {DOC_FIELDS} body }} }}"),
                json!({ "id": doc_id }),
            )
            .await?;
        let doc = d["doc"].clone();
        let ws = s(&doc, "workspaceId");
        let names = self.teammate_names(c, &ws).await?;
        let mut out = summary(&doc, &names);
        if with_body {
            out["markdown"] = json!(self.md(&doc["body"], &names));
        }
        Ok(out)
    }
}

fn summary(d: &Value, names: &HashMap<String, String>) -> Value {
    let by = s(d, "updatedBy");
    json!({
        "id": d["id"],
        "title": d["title"],
        "projectId": d["projectId"],
        "parentId": d["parentId"],
        "version": d["version"],
        "lastEditedBy": names.get(&by),
        "updatedAt": d["updatedAt"],
        "link": match d["projectId"].as_str() {
            Some(p) => format!("/projects/{p}/docs?doc={}", s(d, "id")),
            None => format!("/docs?doc={}", s(d, "id")),
        },
    })
}

#[tool_router(router = integration_tools, vis = "pub(crate)")]
impl PlanioMcp {
    /// List the docs of a project, or the workspace's own docs (page tree
    /// order: parents before their sub-pages).
    #[tool(annotations(title = "List docs", read_only_hint = true))]
    async fn list_docs(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ListDocsParams>,
    ) -> ToolResult {
        done(
            async {
                let project = p.project_id.as_deref().filter(|x| !x.is_empty());
                let ws = match project {
                    Some(pid) => self.project_ws(&c, pid).await?,
                    None => self.workspace(&c, p.workspace_id.as_deref()).await?,
                };
                let d = self
                    .gql(
                        &c,
                        &format!("query($w: ID!, $p: ID) {{ docs(workspaceId: $w, projectId: $p) {{ {DOC_FIELDS} }} }}"),
                        json!({ "w": ws, "p": project }),
                    )
                    .await?;
                let names = self.teammate_names(&c, &ws).await?;
                let docs: Vec<Value> = d["docs"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|x| summary(x, &names))
                    .collect();
                Ok(json!({ "workspaceId": ws, "projectId": project, "docs": docs }))
            }
            .await,
        )
    }

    /// Read a doc as Markdown, with its title, version and last editor.
    #[tool(annotations(title = "Read doc", read_only_hint = true))]
    async fn read_doc(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<DocIdParams>,
    ) -> ToolResult {
        done(self.doc_json(&c, &p.doc_id, true).await)
    }

    /// Create a doc in a project (its Docs tab) or in the workspace, from
    /// Markdown.
    #[tool(annotations(title = "Create doc"))]
    async fn create_doc(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<CreateDocParams>,
    ) -> ToolResult {
        done(
            async {
                let project = p.project_id.as_deref().filter(|x| !x.is_empty());
                let ws = match project {
                    Some(pid) => self.project_ws(&c, pid).await?,
                    None => self.workspace(&c, p.workspace_id.as_deref()).await?,
                };
                let body = self.doc(&c, &ws, p.markdown.as_deref().unwrap_or_default()).await?;
                let d = self
                    .gql(
                        &c,
                        "mutation($i: CreateDocInput!) { createDoc(input: $i) { id } }",
                        json!({ "i": { "workspaceId": ws, "projectId": project, "parentId": p.parent_id,
                                       "title": p.title, "body": body, "requestId": request_id() } }),
                    )
                    .await?;
                self.doc_json(&c, &s(&d, "createDoc.id"), false).await
            }
            .await,
        )
    }

    /// Change a doc's title and/or body (Markdown; replace or append). The
    /// previous content is kept in the doc's version history.
    #[tool(annotations(title = "Update doc"))]
    async fn update_doc(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<UpdateDocParams>,
    ) -> ToolResult {
        done(
            async {
                let cur = self
                    .gql(
                        &c,
                        "query($id: ID!) { doc(id: $id) { workspaceId body version } }",
                        json!({ "id": p.doc_id }),
                    )
                    .await?;
                let ws = s(&cur, "doc.workspaceId");
                let body = match (&p.markdown, &p.append_markdown) {
                    (Some(md), _) => Some(self.doc(&c, &ws, md).await?),
                    (None, Some(extra)) => {
                        let names = self.teammate_names(&c, &ws).await?;
                        let old = self.md(&cur["doc"]["body"], &names);
                        Some(self.doc(&c, &ws, &format!("{}\n\n{extra}", old.trim_end())).await?)
                    }
                    (None, None) => None,
                };
                if body.is_none() && p.title.is_none() {
                    return Err("nothing to change: pass title, markdown or append_markdown".into());
                }
                self.gql(
                    &c,
                    "mutation($i: UpdateDocInput!) { updateDoc(input: $i) { id } }",
                    json!({ "i": { "id": p.doc_id, "title": p.title, "body": body,
                                   "baseVersion": cur["doc"]["version"], "requestId": request_id() } }),
                )
                .await?;
                self.doc_json(&c, &p.doc_id, false).await
            }
            .await,
        )
    }

    /// List a project's intake forms (link, enabled, members only, fields
    /// and how they map to tasks, number of submissions).
    #[tool(annotations(title = "List forms", read_only_hint = true))]
    async fn list_forms(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<ProjectIdParams>,
    ) -> ToolResult {
        done(
            async {
                let d = self
                    .gql(
                        &c,
                        "query($p: ID!) { intakeForms(projectId: $p) { id title description link isEnabled membersOnly submissionCount fields { id kind label required options mapTo } } }",
                        json!({ "p": p.project_id }),
                    )
                    .await?;
                Ok(json!({ "projectId": p.project_id, "forms": d["intakeForms"] }))
            }
            .await,
        )
    }

    /// List a form's submissions, newest first, with the task each created.
    #[tool(annotations(title = "List form submissions", read_only_hint = true))]
    async fn list_form_submissions(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<SubmissionsParams>,
    ) -> ToolResult {
        done(
            async {
                let d = self
                    .gql(
                        &c,
                        "query($f: ID!, $n: Int) { intakeFormSubmissions(formId: $f, limit: $n) { id taskId submitterEmail createdAt answers { label value files } } }",
                        json!({ "f": p.form_id, "n": p.limit.unwrap_or(20).min(200) }),
                    )
                    .await?;
                Ok(json!({ "formId": p.form_id, "submissions": d["intakeFormSubmissions"] }))
            }
            .await,
        )
    }

    /// Recent webhook deliveries of a workspace (admins and owners only):
    /// event, status, attempts, response code, latency and error.
    #[tool(annotations(title = "List webhook deliveries", read_only_hint = true))]
    async fn list_webhook_deliveries(
        &self,
        Extension(c): Extension<Principal>,
        Parameters(p): Parameters<DeliveriesParams>,
    ) -> ToolResult {
        done(
            async {
                let ws = self.workspace(&c, p.workspace_id.as_deref()).await?;
                let hooks = self
                    .gql(
                        &c,
                        "query($w: ID!) { webhooks(workspaceId: $w) { id url isEnabled disabledReason } }",
                        json!({ "w": ws }),
                    )
                    .await?;
                let limit = p.limit.unwrap_or(20).min(100) as usize;
                let mut out = Vec::new();
                for h in hooks["webhooks"].as_array().cloned().unwrap_or_default() {
                    let id = s(&h, "id");
                    if p.webhook_id.as_deref().is_some_and(|w| w != id) {
                        continue;
                    }
                    let d = self
                        .gql(
                            &c,
                            "query($id: ID!, $n: Int) { webhookDeliveries(webhookId: $id, limit: $n) { id eventType status attempts responseCode latencyMs error createdAt deliveredAt nextAttemptAt } }",
                            json!({ "id": id, "n": limit }),
                        )
                        .await?;
                    for mut x in d["webhookDeliveries"].as_array().cloned().unwrap_or_default() {
                        if p.status.as_deref().is_some_and(|st| x["status"] != st) {
                            continue;
                        }
                        x["webhookId"] = json!(id);
                        x["url"] = h["url"].clone();
                        out.push(x);
                    }
                }
                out.sort_by_key(|a| std::cmp::Reverse(s(a, "createdAt")));
                out.truncate(limit);
                Ok(json!({ "workspaceId": ws, "webhooks": hooks["webhooks"], "deliveries": out }))
            }
            .await,
        )
    }
}
