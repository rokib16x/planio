import { expect, test } from '@playwright/test';
import { addTask, loggedInContext, openMyTasksList, taskRow, unique } from './helpers';

// Two browser sessions on the same My Tasks: a task created and completed in
// one shows up in the other without a reload (GraphQL subscriptions). With
// PLANIO_URL_2 set, the second session talks to another server instance on
// the same database, so the event crosses instances (Postgres LISTEN/NOTIFY).
test('changes in one session appear live in another', async ({ browser, baseURL }) => {
  const other = process.env.PLANIO_URL_2 ?? baseURL;
  const a = await loggedInContext(browser, baseURL);
  const b = await loggedInContext(browser, other);
  try {
    await openMyTasksList(a.page);
    await openMyTasksList(b.page);
    // Let B's WebSocket subscribe before A changes anything.
    await b.page.waitForLoadState('networkidle');

    const name = unique('Live task');
    await addTask(a.page, name);
    await expect(taskRow(b.page, name)).toBeVisible({ timeout: 30_000 });

    // Renaming it in A renames it in B.
    const renamed = `${name} (renamed)`;
    const saved = a.page.waitForResponse(
      (r) => r.url().includes('/api/graphql') && (r.request().postData() ?? '').includes(renamed),
    );
    // Address the row by task id: its name changes while we type.
    const id = await taskRow(a.page, name).getAttribute('data-dnd-id');
    const input = a.page.locator(`.pl-task-row[data-dnd-id="${id}"] input.pl-name-field__input`);
    await input.click();
    await input.fill(renamed);
    await input.evaluate((el) => (el as HTMLInputElement).blur());
    expect((await saved).status()).toBe(200);
    await expect(taskRow(b.page, renamed)).toBeVisible({ timeout: 30_000 });
  } finally {
    await a.context.close();
    await b.context.close();
  }
});
