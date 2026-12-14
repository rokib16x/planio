//! GraphQL documents of custom fields, saved views and bulk actions.

macro_rules! field_sel {
    () => {
        "id workspaceId projectId name description type numberFormat unit decimals archived options { id fieldId name color position archived }"
    };
}
macro_rules! scoped_sel {
    () => {
        concat!(
            "fieldId position columnWidth columnOrder columnVisible boardVisible field { ",
            field_sel!(),
            " }"
        )
    };
}
macro_rules! value_sel {
    () => {
        "taskId fieldId text number date checked teammateId optionIds"
    };
}
macro_rules! view_sel {
    () => {
        "id workspaceId projectId teammateId name viewKind shared isDefault config position"
    };
}

pub const PROJECT_FIELDS: &str = concat!(
    "query ProjectFields($p: ID!) { projectCustomFields(projectId: $p) { ",
    scoped_sel!(),
    " } projectFieldValues(projectId: $p) { ",
    value_sel!(),
    " } }"
);

pub const MY_TASKS_FIELDS: &str = concat!(
    "query MyTasksFields($w: ID!) { myTasksCustomFields(workspaceId: $w) { ",
    scoped_sel!(),
    " } myTasksFieldValues(workspaceId: $w) { ",
    value_sel!(),
    " } }"
);

pub const LIBRARY_FIELDS: &str = concat!(
    "query LibraryFields($w: ID!) { libraryCustomFields(workspaceId: $w) { ",
    field_sel!(),
    " } }"
);

pub const WORKSPACE_FIELDS: &str = concat!(
    "query WorkspaceFields($w: ID!) { workspaceCustomFields(workspaceId: $w) { ",
    field_sel!(),
    " } }"
);

pub const TASK_FIELDS: &str = concat!(
    "query TaskFields($t: ID!) { taskCustomFields(taskId: $t) { fields { ",
    field_sel!(),
    " } values { ",
    value_sel!(),
    " } } }"
);

pub const TASK_VALUES: &str = concat!(
    "query TaskValues($t: [ID!]!) { taskFieldValues(taskIds: $t) { ",
    value_sel!(),
    " } }"
);

pub const CREATE_FIELD: &str = concat!(
    "mutation CreateField($input: CreateCustomFieldInput!) { createCustomField(input: $input) { ",
    field_sel!(),
    " } }"
);
pub const UPDATE_FIELD: &str = concat!(
    "mutation UpdateField($input: UpdateCustomFieldInput!) { updateCustomField(input: $input) { ",
    field_sel!(),
    " } }"
);
pub const DELETE_FIELD: &str = "mutation DeleteField($input: DeleteCustomFieldInput!) { deleteCustomField(input: $input) { id } }";
pub const CREATE_OPTION: &str = concat!(
    "mutation CreateOption($input: CreateCustomFieldOptionInput!) { createCustomFieldOption(input: $input) { ",
    field_sel!(),
    " } }"
);
pub const UPDATE_OPTION: &str = concat!(
    "mutation UpdateOption($input: UpdateCustomFieldOptionInput!) { updateCustomFieldOption(input: $input) { ",
    field_sel!(),
    " } }"
);
pub const REORDER_OPTIONS: &str = concat!(
    "mutation ReorderOptions($input: ReorderCustomFieldOptionsInput!) { reorderCustomFieldOptions(input: $input) { ",
    field_sel!(),
    " } }"
);
pub const DELETE_OPTION: &str = concat!(
    "mutation DeleteOption($input: DeleteCustomFieldOptionInput!) { deleteCustomFieldOption(input: $input) { ",
    field_sel!(),
    " } }"
);
pub const ADD_TO_PROJECT: &str = concat!(
    "mutation AddFieldToProject($input: ProjectCustomFieldInput!) { addCustomFieldToProject(input: $input) { ",
    scoped_sel!(),
    " } }"
);
pub const REMOVE_FROM_PROJECT: &str = concat!(
    "mutation RemoveFieldFromProject($input: ProjectCustomFieldInput!) { removeCustomFieldFromProject(input: $input) { ",
    scoped_sel!(),
    " } }"
);
pub const UPDATE_PROJECT_FIELD: &str = "mutation UpdateProjectField($input: UpdateProjectCustomFieldInput!) { updateProjectCustomField(input: $input) { fieldId } }";
pub const UPDATE_MY_COLUMN: &str = "mutation UpdateMyFieldColumn($input: UpdateMyTasksCustomFieldColumnInput!) { updateMyTasksCustomFieldColumn(input: $input) { fieldId } }";
pub const SET_VALUE: &str = concat!(
    "mutation SetFieldValue($input: SetTaskFieldValueInput!) { setTaskFieldValue(input: $input) { taskId fieldId value { ",
    value_sel!(),
    " } } }"
);

pub const SAVED_VIEWS: &str = concat!(
    "query SavedViews($w: ID!, $p: ID) { savedViews(workspaceId: $w, projectId: $p) { ",
    view_sel!(),
    " } }"
);
pub const CREATE_VIEW: &str = concat!(
    "mutation CreateView($input: CreateSavedViewInput!) { createSavedView(input: $input) { ",
    view_sel!(),
    " } }"
);
pub const UPDATE_VIEW: &str = concat!(
    "mutation UpdateView($input: UpdateSavedViewInput!) { updateSavedView(input: $input) { ",
    view_sel!(),
    " } }"
);
pub const DELETE_VIEW: &str =
    "mutation DeleteView($input: DeleteSavedViewInput!) { deleteSavedView(input: $input) { id } }";
pub const SET_VIEW_DEFAULT: &str = concat!(
    "mutation SetViewDefault($input: SetSavedViewDefaultInput!) { setSavedViewDefault(input: $input) { ",
    view_sel!(),
    " } }"
);

/// The task selection of bulk results: what the list and board read.
macro_rules! bulk_sel {
    () => {
        concat!(
            "taskIds createdTaskIds deletedTaskIds removedTeammateTaskIds removedProjectTaskIds
  tasks { id name description assigneeId isNew taskParentId completedAt completed taskPriorityId dueDate dueTime createdBy createdAt updatedAt position
          taskTags { id tagId taskId createdAt updatedAt tag { id name color { id name color createdAt updatedAt } createdAt updatedAt } } }
  teammateTasks { id taskId teammateId teammateTaskSectionId workspaceId position createdAt updatedAt }
  projectTasks { id taskId projectId projectTaskSectionId position createdAt updatedAt }
  fieldValues { ",
            value_sel!(),
            " }"
        )
    };
}

pub const BULK_UPDATE: &str = concat!(
    "mutation BulkUpdate($input: BulkUpdateTasksInput!) { bulkUpdateTasks(input: $input) { ",
    bulk_sel!(),
    " } }"
);
pub const BULK_UNDELETE: &str = concat!(
    "mutation BulkUndelete($input: BulkUndeleteTasksInput!) { bulkUndeleteTasks(input: $input) { ",
    bulk_sel!(),
    " } }"
);

// ------------------------------------------------------------------ subscriptions

pub const FIELDS_CHANGED: &str = "subscription FieldsChanged($workspaceId: ID!, $requestId: String!) { customFieldsChanged(workspaceId: $workspaceId, requestId: $requestId) { workspaceId projectId fieldId } }";
pub const VALUES_CHANGED: &str = concat!(
    "subscription ValuesChanged($workspaceId: ID!, $requestId: String!) { taskFieldValuesChanged(workspaceId: $workspaceId, requestId: $requestId) { values { ",
    value_sel!(),
    " } cleared { taskId fieldId } } }"
);
pub const VIEWS_CHANGED: &str = "subscription ViewsChanged($workspaceId: ID!, $requestId: String!) { savedViewsChanged(workspaceId: $workspaceId, requestId: $requestId) { workspaceId projectId viewId } }";
pub const BULK_CHANGED: &str = concat!(
    "subscription BulkChanged($workspaceId: ID!, $requestId: String!) { tasksBulkChanged(workspaceId: $workspaceId, requestId: $requestId) { ",
    bulk_sel!(),
    " } }"
);
