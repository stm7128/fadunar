const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// Disable default browser context menu
document.addEventListener('contextmenu', e => e.preventDefault());

document.addEventListener('DOMContentLoaded', () => {
  const dropZone = document.getElementById('drop-zone');
  const btnSelectFolder = document.getElementById('btn-select-folder');
  const defaultFolderInput = document.getElementById('default-folder');
  const namingTemplateInput = document.getElementById('naming-template');
  const concurrencyLimitInput = document.getElementById('concurrency-limit');
  const duplicateActionInput = document.getElementById('duplicate-action');
  const deleteOriginalInput = document.getElementById('delete-original');
  const notifyMinFilesInput = document.getElementById('notify-min-files');
  const notifyMinTimeInput = document.getElementById('notify-min-time');
  const taskQueue = document.getElementById('task-queue');

  const queueStatusContainer = document.getElementById('queue-status-container');
  const queueProgressText = document.getElementById('queue-progress-text');
  const progressBarsContainer = document.getElementById('progress-bars-container');

  const heldPanel = document.getElementById('held-panel');
  const heldSummary = document.getElementById('held-summary');
  const heldList = document.getElementById('held-list');
  const btnHeldRetryAll = document.getElementById('btn-held-retry-all');
  const btnHeldFallbackAll = document.getElementById('btn-held-fallback-all');
  const btnHeldSkipAll = document.getElementById('btn-held-skip-all');

  const historyList = document.getElementById('history-list');

  const MAX_HISTORY_ITEMS = 100;
  const MAX_LOG_ITEMS = 200;
  const RESOLVE_CONCURRENCY = 8;

  const resolveQueue = [];
  const extractQueue = [];
  const heldItems = new Map();
  const inFlightPaths = new Set();
  const activeProgressBars = new Map();

  let activeResolveCount = 0;
  let activeExtractCount = 0;
  let isDropBatchActive = false;
  let batchTotal = 0;
  let batchExtracted = 0;
  let batchHeld = 0;
  let batchStartTime = 0;
  let taskSequence = 0;

  function clampInt(value, fallback, min, max = Number.MAX_SAFE_INTEGER) {
    const parsed = parseInt(value, 10);
    if (!Number.isFinite(parsed)) {
      return fallback;
    }
    return Math.min(max, Math.max(min, parsed));
  }

  function nextTaskId() {
    if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
      return crypto.randomUUID();
    }
    taskSequence += 1;
    return `task-${Date.now()}-${taskSequence}`;
  }

  function extractFileName(filePath) {
    return filePath.split('\\').pop().split('/').pop();
  }

  // Load saved settings
  const savedFolder = localStorage.getItem('defaultFolder') || '';
  const savedTemplate = localStorage.getItem('namingTemplate') || '$AUTHOR/$TITLE';
  const savedConcurrency = String(clampInt(localStorage.getItem('concurrencyLimit'), 3, 1, 20));
  const savedDuplicateAction = localStorage.getItem('duplicateAction') || 'rename';
  const savedDeleteOriginal = localStorage.getItem('deleteOriginal') === 'true';
  const savedMinFiles = String(clampInt(localStorage.getItem('notifyMinFiles'), 3, 1));
  const savedMinTime = String(clampInt(localStorage.getItem('notifyMinTime'), 30, 1));

  defaultFolderInput.value = savedFolder;
  namingTemplateInput.value = savedTemplate;
  concurrencyLimitInput.value = savedConcurrency;
  duplicateActionInput.value = savedDuplicateAction;
  deleteOriginalInput.checked = savedDeleteOriginal;
  notifyMinFilesInput.value = savedMinFiles;
  notifyMinTimeInput.value = savedMinTime;

  namingTemplateInput.addEventListener('change', (e) => {
    localStorage.setItem('namingTemplate', e.target.value);
  });

  concurrencyLimitInput.addEventListener('change', (e) => {
    const clamped = String(clampInt(e.target.value, 3, 1, 20));
    e.target.value = clamped;
    localStorage.setItem('concurrencyLimit', clamped);
    pumpExtractQueue();
  });

  duplicateActionInput.addEventListener('change', (e) => {
    localStorage.setItem('duplicateAction', e.target.value);
  });

  deleteOriginalInput.addEventListener('change', (e) => {
    localStorage.setItem('deleteOriginal', e.target.checked);
  });

  notifyMinFilesInput.addEventListener('change', (e) => {
    const clamped = String(clampInt(e.target.value, 3, 1));
    e.target.value = clamped;
    localStorage.setItem('notifyMinFiles', clamped);
  });

  notifyMinTimeInput.addEventListener('change', (e) => {
    const clamped = String(clampInt(e.target.value, 30, 1));
    e.target.value = clamped;
    localStorage.setItem('notifyMinTime', clamped);
  });

  const btnResetSettings = document.getElementById('btn-reset-settings');
  if (btnResetSettings) {
    btnResetSettings.addEventListener('click', () => {
      if (confirm('保存されている設定（出力先、命名規則、同時解凍数など）を全て初期化しますか？')) {
        localStorage.clear();
        location.reload();
      }
    });
  }

  btnSelectFolder.addEventListener('click', async () => {
    try {
      const selected = await invoke('select_directory');
      if (selected) {
        defaultFolderInput.value = selected;
        localStorage.setItem('defaultFolder', selected);
      }
    } catch (e) {
      console.error(e);
    }
  });

  // Listen to Tauri's native drop event
  listen('tauri://drag-drop', async (event) => {
    dropZone.classList.remove('drag-over');

    const rawFiles = event.payload.paths || event.payload;
    if (!rawFiles || rawFiles.length === 0) {
      return;
    }

    if (!defaultFolderInput.value.trim()) {
      addTask('⚠️ デフォルト保存先フォルダを先に選択してください');
      return;
    }

    let classification;
    try {
      classification = await invoke('classify_dropped_files', { paths: rawFiles });
    } catch (err) {
      addTask(`エラー: ファイル判定に失敗しました (${err})`);
      return;
    }

    const {
      valid: validFiles,
      ignored_non_zip: ignoredCount,
      ignored_unknown_id: nonIdCount,
    } = classification;

    if (ignoredCount > 0) {
      addTask(`⚠️ ${ignoredCount}件のZIP以外のファイルを無視しました`);
    }
    if (nonIdCount > 0) {
      addTask(`⚠️ ${nonIdCount}件の非対応ZIP(ID不明)を無視しました`);
    }

    const freshFiles = [];
    let duplicateDropCount = 0;
    for (const filePath of validFiles) {
      if (inFlightPaths.has(filePath)) {
        duplicateDropCount += 1;
      } else {
        inFlightPaths.add(filePath);
        freshFiles.push(filePath);
      }
    }

    if (duplicateDropCount > 0) {
      addTask(`ℹ️ ${duplicateDropCount}件の処理中または保留中のファイルを重複ドロップから除外しました`);
    }

    if (freshFiles.length > 0) {
      if (!isDropBatchActive) {
        batchStartTime = Date.now();
        isDropBatchActive = true;
      }

      addTask(`✅ ${freshFiles.length}件のZIPファイルをキューに追加しました`);
      freshFiles.forEach((filePath) => {
        const fileName = extractFileName(filePath);
        addTask(`⏳ メタデータ確認待機中: ${fileName}`);
        resolveQueue.push({
          filePath,
          fromBatch: true,
        });
      });

      batchTotal += freshFiles.length;
      updateQueueUI();
      pumpResolveQueue();
    }
  });

  function updateQueueUI() {
    const hasWork =
      batchTotal > 0 ||
      activeResolveCount > 0 ||
      activeExtractCount > 0 ||
      resolveQueue.length > 0 ||
      extractQueue.length > 0;

    queueStatusContainer.classList.toggle('is-hidden', !hasWork);
    if (hasWork) {
      const heldSuffix = heldItems.size > 0 ? `（要確認: ${heldItems.size}件）` : '';
      queueProgressText.textContent = `${batchExtracted} / ${batchTotal} 解凍済み${heldSuffix}`;
    }
  }

  function renderHeldPanel() {
    const count = heldItems.size;
    heldPanel.classList.toggle('is-hidden', count === 0);
    heldSummary.textContent = `${count}件が保留中`;
    heldList.replaceChildren();

    if (count === 0) {
      return;
    }

    const fragment = document.createDocumentFragment();
    for (const item of heldItems.values()) {
      const row = document.createElement('div');
      row.className = 'held-item';

      const info = document.createElement('div');
      info.className = 'held-info';

      const titleRow = document.createElement('div');
      titleRow.className = 'held-title-row';

      const idBadge = document.createElement('span');
      idBadge.className = 'held-work-id';
      idBadge.textContent = item.workId;

      const fileSpan = document.createElement('span');
      fileSpan.className = 'held-filename';
      fileSpan.title = item.filePath;
      fileSpan.textContent = item.fileName;

      titleRow.appendChild(idBadge);
      titleRow.appendChild(fileSpan);

      const reasonDiv = document.createElement('div');
      reasonDiv.className = 'held-reason';
      reasonDiv.textContent = `理由: ${item.issueMessage}`;

      const previewDiv = document.createElement('div');
      previewDiv.className = 'held-preview';
      previewDiv.textContent = `フォールバック保存先: ${item.fallbackPreview}`;

      info.appendChild(titleRow);
      info.appendChild(reasonDiv);
      info.appendChild(previewDiv);

      const actions = document.createElement('div');
      actions.className = 'held-item-actions';

      const retryBtn = document.createElement('button');
      retryBtn.type = 'button';
      retryBtn.className = 'btn-secondary-sm';
      retryBtn.textContent = '再試行';
      retryBtn.addEventListener('click', () => retryHeldItems([item.filePath]));

      const fallbackBtn = document.createElement('button');
      fallbackBtn.type = 'button';
      fallbackBtn.className = 'btn-warning-sm';
      fallbackBtn.textContent = 'フォールバック解凍';
      fallbackBtn.addEventListener('click', () => fallbackHeldItems([item.filePath]));

      const skipBtn = document.createElement('button');
      skipBtn.type = 'button';
      skipBtn.className = 'btn-danger-sm';
      skipBtn.textContent = 'スキップ';
      skipBtn.addEventListener('click', () => skipHeldItems([item.filePath]));

      actions.appendChild(retryBtn);
      actions.appendChild(fallbackBtn);
      actions.appendChild(skipBtn);

      row.appendChild(info);
      row.appendChild(actions);
      fragment.appendChild(row);
    }

    heldList.appendChild(fragment);
  }

  function retryHeldItems(filePaths) {
    let enqueued = 0;
    for (const filePath of filePaths) {
      const item = heldItems.get(filePath);
      if (!item) {
        continue;
      }
      heldItems.delete(filePath);
      addTask(`🔄 再試行をキューに追加: ${item.fileName}`);
      resolveQueue.push({
        filePath: item.filePath,
        fromBatch: false,
      });
      enqueued += 1;
    }

    if (enqueued > 0) {
      renderHeldPanel();
      updateQueueUI();
      pumpResolveQueue();
    }
  }

  function fallbackHeldItems(filePaths) {
    let enqueued = 0;
    for (const filePath of filePaths) {
      const item = heldItems.get(filePath);
      if (!item) {
        continue;
      }
      heldItems.delete(filePath);
      addTask(`⚠️ フォールバック解凍をキューに追加: ${item.fileName}`);
      extractQueue.push({
        filePath: item.filePath,
        fileName: item.fileName,
        outputBase: item.outputBase,
        template: item.template,
        metadata: null,
        isFallback: true,
        heldSnapshot: item,
        fromBatch: false,
      });
      enqueued += 1;
    }

    if (enqueued > 0) {
      renderHeldPanel();
      updateQueueUI();
      pumpExtractQueue();
    }
  }

  function skipHeldItems(filePaths) {
    let skipped = 0;
    for (const filePath of filePaths) {
      const item = heldItems.get(filePath);
      if (!item) {
        continue;
      }
      heldItems.delete(filePath);
      inFlightPaths.delete(filePath);
      addTask(`⏭️ 保留をスキップしました: ${item.fileName}`);
      skipped += 1;
    }

    if (skipped > 0) {
      renderHeldPanel();
      updateQueueUI();
    }
  }

  btnHeldRetryAll.addEventListener('click', () => {
    retryHeldItems(Array.from(heldItems.keys()));
  });

  btnHeldFallbackAll.addEventListener('click', () => {
    fallbackHeldItems(Array.from(heldItems.keys()));
  });

  btnHeldSkipAll.addEventListener('click', () => {
    skipHeldItems(Array.from(heldItems.keys()));
  });

  function pumpResolveQueue() {
    while (activeResolveCount < RESOLVE_CONCURRENCY && resolveQueue.length > 0) {
      const job = resolveQueue.shift();
      activeResolveCount += 1;
      resolveSingleItem(job);
    }
  }

  function pumpExtractQueue() {
    const limit = clampInt(concurrencyLimitInput.value, 3, 1, 20);

    while (activeExtractCount < limit && extractQueue.length > 0) {
      const job = extractQueue.shift();
      activeExtractCount += 1;
      extractSingleZip(job);
    }
  }

  function checkQueuesDrained() {
    const queuesDrained =
      resolveQueue.length === 0 &&
      extractQueue.length === 0 &&
      activeResolveCount === 0 &&
      activeExtractCount === 0;

    if (!queuesDrained) {
      return;
    }

    if (isDropBatchActive) {
      const elapsedSeconds = (Date.now() - batchStartTime) / 1000;
      const minFiles = clampInt(notifyMinFilesInput.value, 3, 1);
      const minTime = clampInt(notifyMinTimeInput.value, 30, 1);

      if (batchHeld > 0) {
        checkAndSendNotification(`${batchExtracted}件完了 / ${batchHeld}件が要確認`);
      } else if (batchTotal >= minFiles || elapsedSeconds >= minTime) {
        checkAndSendNotification(
          `すべての解凍処理が完了しました (${batchExtracted}件 / ${Math.round(elapsedSeconds)}秒)`
        );
      }

      isDropBatchActive = false;
      batchTotal = 0;
      batchExtracted = 0;
      batchHeld = 0;
      batchStartTime = 0;
      addTask('キューの処理が完了しました。');
    }

    updateQueueUI();
  }

  async function resolveSingleItem(job) {
    const { filePath, fromBatch } = job;
    const fileName = extractFileName(filePath);
    const outputBase = defaultFolderInput.value;
    const template = namingTemplateInput.value;

    try {
      const res = await invoke('resolve_metadata', {
        filePathStr: filePath,
        template,
      });

      if (res.ready && res.metadata) {
        extractQueue.push({
          filePath,
          fileName,
          outputBase,
          template,
          metadata: res.metadata,
          isFallback: false,
          heldSnapshot: null,
          fromBatch,
        });
        pumpExtractQueue();
      } else {
        const issueMessage = res.issue_message || 'メタデータの取得に失敗しました';
        heldItems.set(filePath, {
          filePath,
          fileName,
          workId: res.work_id,
          outputBase,
          template,
          fallbackPreview: res.fallback_preview,
          issueMessage,
        });
        if (fromBatch) {
          batchHeld += 1;
        }
        renderHeldPanel();
        addTask(`⚠️ 保留 (${fileName}): ${issueMessage}`);
      }
    } catch (err) {
      inFlightPaths.delete(filePath);
      addTask(`エラー (${fileName}): ${err}`);
    } finally {
      activeResolveCount -= 1;
      updateQueueUI();
      pumpResolveQueue();
      checkQueuesDrained();
    }
  }

  function createProgressElement(fileName) {
    const progressEl = document.createElement('div');

    const header = document.createElement('div');
    header.className = 'progress-header';

    const nameSpan = document.createElement('span');
    nameSpan.className = 'p-filename progress-filename';
    nameSpan.textContent = fileName;

    const percentSpan = document.createElement('span');
    percentSpan.className = 'p-percent';
    percentSpan.textContent = '0%';

    header.appendChild(nameSpan);
    header.appendChild(percentSpan);

    const track = document.createElement('div');
    track.className = 'progress-track';

    const bar = document.createElement('div');
    bar.className = 'p-bar';
    track.appendChild(bar);

    progressEl.appendChild(header);
    progressEl.appendChild(track);
    return progressEl;
  }

  function appendHistoryEntry(result, fileName) {
    const historyEmpty = document.getElementById('history-empty');
    if (historyEmpty) {
      historyEmpty.remove();
    }

    const historyEl = document.createElement('div');
    historyEl.className = 'history-item';

    const infoDiv = document.createElement('div');
    infoDiv.className = 'history-info';

    const titleRow = document.createElement('div');
    titleRow.className = 'history-title-row';

    const titleSpan = document.createElement('span');
    titleSpan.className = 'history-title';
    titleSpan.title = result.title || 'タイトル不明';
    titleSpan.textContent = result.title || 'タイトル不明';
    titleRow.appendChild(titleSpan);

    if (result.is_fallback) {
      const badgeSpan = document.createElement('span');
      badgeSpan.className = 'history-badge-fallback';
      badgeSpan.textContent = 'フォールバック';
      titleRow.appendChild(badgeSpan);
    }

    const fileSpan = document.createElement('span');
    fileSpan.className = 'history-filename';
    fileSpan.title = fileName;
    fileSpan.textContent = fileName;

    infoDiv.appendChild(titleRow);
    infoDiv.appendChild(fileSpan);

    const openBtn = document.createElement('button');
    openBtn.type = 'button';
    openBtn.className = 'btn-open-folder';
    openBtn.textContent = 'フォルダを開く';
    openBtn.addEventListener('click', async () => {
      try {
        await invoke('open_folder', { path: result.output_path });
      } catch (err) {
        addTask(`フォルダを開けませんでした: ${err}`);
      }
    });

    historyEl.appendChild(infoDiv);
    historyEl.appendChild(openBtn);

    historyList.prepend(historyEl);
    while (historyList.children.length > MAX_HISTORY_ITEMS) {
      historyList.lastElementChild.remove();
    }
  }

  async function extractSingleZip(job) {
    const {
      filePath,
      fileName,
      outputBase,
      template,
      metadata,
      isFallback,
      heldSnapshot,
      fromBatch,
    } = job;
    const taskId = nextTaskId();

    const progressEl = createProgressElement(fileName);
    activeProgressBars.set(taskId, progressEl);
    progressBarsContainer.appendChild(progressEl);

    addTask(`▶️ 解凍開始: ${fileName}`);

    try {
      const result = await invoke('extract_work_zip', {
        taskId,
        filePathStr: filePath,
        outputBase,
        template,
        metadata,
        duplicateAction: duplicateActionInput.value,
        deleteOriginal: deleteOriginalInput.checked,
        isFallback,
      });

      inFlightPaths.delete(filePath);

      if (result.success) {
        if (fromBatch) {
          batchExtracted += 1;
        }
        addTask(result.message);

        if (!result.skipped && result.output_path) {
          appendHistoryEntry(result, fileName);
        }
      }
    } catch (err) {
      addTask(`エラー (${fileName}): ${err}`);
      if (isFallback && heldSnapshot) {
        heldItems.set(filePath, {
          ...heldSnapshot,
          issueMessage: `フォールバック解凍エラー: ${err}`,
        });
        renderHeldPanel();
      } else {
        inFlightPaths.delete(filePath);
      }
    } finally {
      activeProgressBars.delete(taskId);
      progressEl.remove();

      activeExtractCount -= 1;
      updateQueueUI();
      pumpExtractQueue();
      checkQueuesDrained();
    }
  }

  async function checkAndSendNotification(body) {
    try {
      let permissionGranted = await invoke('plugin:notification|is_permission_granted');
      if (!permissionGranted) {
        const permission = await invoke('plugin:notification|request_permission');
        permissionGranted = permission === 'granted';
      }
      if (permissionGranted) {
        await invoke('plugin:notification|notify', { options: { title: 'Fadunar', body } });
      }
    } catch (e) {
      console.error('Notification error:', e);
    }
  }

  // Listen to progress updates
  listen('extract-progress', (event) => {
    const { task_id: taskId, file, current, total } = event.payload;
    const progressEl = activeProgressBars.get(taskId);

    if (progressEl) {
      const percent = total > 0 ? Math.min(100, Math.floor((current / total) * 100)) : 0;
      progressEl.querySelector('.p-bar').style.width = `${percent}%`;
      progressEl.querySelector('.p-percent').textContent = `${percent}%`;
      progressEl.querySelector('.p-filename').textContent = file;
    }
  });

  listen('tauri://drag-enter', () => {
    dropZone.classList.add('drag-over');
  });

  listen('tauri://drag-leave', () => {
    dropZone.classList.remove('drag-over');
  });

  function addTask(message) {
    if (taskQueue.children.length === 1 && taskQueue.children[0].textContent.includes('タスクはありません')) {
      taskQueue.replaceChildren();
    }

    const taskEl = document.createElement('div');
    taskEl.className = 'task-item';
    taskEl.textContent = message;
    taskQueue.prepend(taskEl);
    while (taskQueue.children.length > MAX_LOG_ITEMS) {
      taskQueue.lastElementChild.remove();
    }
  }
});
