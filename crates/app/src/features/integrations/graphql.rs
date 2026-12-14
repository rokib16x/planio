//! GraphQL documents of the integrations area.

pub const PALETTE_SEARCH: &str = "query PaletteSearch($w: ID!, $q: String!) {
  paletteSearch(workspaceId: $w, query: $q, limit: 30) { kind id title subtitle href completed projectId }
}";

pub const PALETTE_RECENT: &str = "query PaletteRecent($w: ID!) {
  paletteRecent(workspaceId: $w, limit: 8) { kind id title subtitle href completed projectId }
}";

pub const RECORD_VISIT: &str =
    "mutation RecordPaletteVisit($i: RecordPaletteVisitInput!) { recordPaletteVisit(input: $i) }";

// ---- forms

pub const FORM_FIELDS: &str = "id kind label help required options mapTo";

pub const INTAKE_FORMS: &str = "query IntakeForms($p: ID!) {
  intakeForms(projectId: $p) {
    id projectId title description isEnabled membersOnly sectionId assigneeId tagIds confirmationMessage
    link submissionCount updatedAt fields { id kind label help required options mapTo }
  }
}";

pub const CREATE_FORM: &str = "mutation CreateIntakeForm($i: CreateIntakeFormInput!) {
  createIntakeForm(input: $i) {
    id projectId title description isEnabled membersOnly sectionId assigneeId tagIds confirmationMessage
    link submissionCount updatedAt fields { id kind label help required options mapTo }
  }
}";

pub const UPDATE_FORM: &str = "mutation UpdateIntakeForm($i: UpdateIntakeFormInput!) {
  updateIntakeForm(input: $i) {
    id projectId title description isEnabled membersOnly sectionId assigneeId tagIds confirmationMessage
    link submissionCount updatedAt fields { id kind label help required options mapTo }
  }
}";

pub const DELETE_FORM: &str = "mutation DeleteIntakeForm($id: ID!) { deleteIntakeForm(id: $id) }";

pub const FORM_SUBMISSIONS: &str = "query IntakeFormSubmissions($f: ID!) {
  intakeFormSubmissions(formId: $f, limit: 200) { id taskId submitterEmail createdAt answers { label value files } }
}";

pub const FORM_SUBMITTED: &str = "subscription IntakeFormSubmitted($f: ID!) {
  intakeFormSubmitted(formId: $f) { formId submissionId taskId }
}";

pub const PUBLIC_FORM: &str = "query PublicIntakeForm($id: ID!) {
  publicIntakeForm(id: $id) {
    id title description membersOnly available confirmationMessage captchaProvider captchaSiteKey
    fields { id kind label help required options }
  }
}";

pub const PROJECT_SECTIONS: &str = "query ProjectSections($p: ID!) {
  projectTaskSections(where: {projectID: $p}) { edges { node { id name position } } }
}";

pub const WORKSPACE_TAGS: &str =
    "query WorkspaceTags($w: ID!) { workspaceTags(workspaceId: $w) { id name } }";

// ---- webhooks

pub const WEBHOOK_FIELDS: &str = "id url description events isEnabled consecutiveFailures disabledReason secretHint createdBy createdAt updatedAt";

pub const WEBHOOKS: &str = "query Webhooks($w: ID!) {
  webhooks(workspaceId: $w) { id url description events isEnabled consecutiveFailures disabledReason secretHint createdBy createdAt updatedAt }
  webhookEventTypes { type description }
}";

pub const CREATE_WEBHOOK: &str = "mutation CreateWebhook($i: CreateWebhookInput!) {
  createWebhook(input: $i) { secret webhook { id url description events isEnabled consecutiveFailures disabledReason secretHint createdBy createdAt updatedAt } }
}";

pub const UPDATE_WEBHOOK: &str = "mutation UpdateWebhook($i: UpdateWebhookInput!) {
  updateWebhook(input: $i) { id url description events isEnabled consecutiveFailures disabledReason secretHint createdBy createdAt updatedAt }
}";

pub const DELETE_WEBHOOK: &str = "mutation DeleteWebhook($id: ID!) { deleteWebhook(id: $id) }";

pub const ROTATE_SECRET: &str = "mutation RotateWebhookSecret($id: ID!) {
  rotateWebhookSecret(id: $id) { secret webhook { id url description events isEnabled consecutiveFailures disabledReason secretHint createdBy createdAt updatedAt } }
}";

pub const SEND_TEST: &str =
    "mutation SendTestWebhook($id: ID!) { sendTestWebhook(id: $id) { id } }";

pub const REDELIVER: &str =
    "mutation RedeliverWebhookDelivery($id: ID!) { redeliverWebhookDelivery(id: $id) { id } }";

pub const DELIVERIES: &str = "query WebhookDeliveries($id: ID!) {
  webhookDeliveries(webhookId: $id, limit: 50) {
    id eventType status attempts nextAttemptAt responseCode responseBody latencyMs error payload createdAt deliveredAt
  }
}";

// ---- importers

pub const IMPORT_SOURCES: &str = "query ImportSources($w: ID!) {
  importSources { source label format }
  importJobs(workspaceId: $w, limit: 10) { id projectId source fileName status total processed error createdAt finishedAt report { tasksCreated subtasksCreated skippedExisting } }
}";

pub const REPORT_FIELDS: &str = "rows tasksCreated subtasksCreated sectionsCreated tagsCreated commentsCreated completed assigned unmatchedAssignees skippedExisting warnings";

pub const PREVIEW_IMPORT: &str = "query PreviewImport($i: PreviewImportInput!) {
  previewImport(input: $i) {
    source headers alreadyImportedAt
    mapping { name description section assignee dueDate startDate completed tags parent externalId comments }
    sample { line name section assignee dueDate completed tags parent subtasks comments description }
    report { rows tasksCreated subtasksCreated sectionsCreated tagsCreated commentsCreated completed assigned unmatchedAssignees skippedExisting warnings }
  }
}";

pub const START_IMPORT: &str = "mutation StartImport($i: StartImportInput!) {
  startImport(input: $i) { id projectId status total processed error report { rows tasksCreated subtasksCreated sectionsCreated tagsCreated commentsCreated completed assigned unmatchedAssignees skippedExisting warnings } }
}";

pub const IMPORT_JOB: &str = "query ImportJob($id: ID!) {
  importJob(id: $id) { id projectId status total processed error report { rows tasksCreated subtasksCreated sectionsCreated tagsCreated commentsCreated completed assigned unmatchedAssignees skippedExisting warnings } }
}";

pub const IMPORT_JOB_UPDATED: &str = "subscription ImportJobUpdated($id: ID!) {
  importJobUpdated(jobId: $id) { id projectId status total processed error report { rows tasksCreated subtasksCreated sectionsCreated tagsCreated commentsCreated completed assigned unmatchedAssignees skippedExisting warnings } }
}";

// ---- docs

pub const DOCS: &str = "query Docs($w: ID!, $p: ID) {
  docs(workspaceId: $w, projectId: $p) { id workspaceId projectId parentId title position version updatedBy updatedAt }
}";

pub const DOC: &str = "query Doc($id: ID!) {
  doc(id: $id) { id workspaceId projectId parentId title body position version updatedBy updatedAt }
}";

pub const CREATE_DOC: &str = "mutation CreateDoc($i: CreateDocInput!) {
  createDoc(input: $i) { id workspaceId projectId parentId title body position version updatedBy updatedAt }
}";

pub const UPDATE_DOC: &str = "mutation UpdateDoc($i: UpdateDocInput!) {
  updateDoc(input: $i) { id workspaceId projectId parentId title body position version updatedBy updatedAt }
}";

pub const DELETE_DOC: &str =
    "mutation DeleteDoc($i: DeleteDocInput!) { deleteDoc(input: $i) { id deletedIds } }";

pub const DOC_VERSIONS: &str = "query DocVersions($id: ID!) { docVersions(docId: $id) { id version title body createdBy createdAt } }";

pub const SAVE_VERSION: &str =
    "mutation SaveDocVersion($id: ID!) { saveDocVersion(docId: $id) { id } }";

pub const RESTORE_VERSION: &str = "mutation RestoreDocVersion($i: RestoreDocVersionInput!) {
  restoreDocVersion(input: $i) { id workspaceId projectId parentId title body position version updatedBy updatedAt }
}";

pub const DOC_CHANGED: &str = "subscription DocChanged($id: ID!, $r: String!) {
  docChanged(docId: $id, requestId: $r) { id workspaceId projectId parentId title body position version updatedBy updatedAt }
}";

pub const DOCS_CHANGED: &str = "subscription DocsChanged($w: ID!, $r: String!) {
  docsChanged(workspaceId: $w, requestId: $r) { docId projectId deleted }
}";
