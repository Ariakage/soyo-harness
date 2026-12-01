export type LocaleId = "en-US" | "zh-CN" | "zh-TW";

export const DEFAULT_LOCALE: LocaleId = "en-US";

export interface LanguageOption {
  id: LocaleId;
  nativeLabel: string;
  subtitle: string;
}

export const LANGUAGE_OPTIONS: readonly LanguageOption[] = [
  {
    id: "en-US",
    nativeLabel: "English (United States)",
    subtitle: "English (United States)",
  },
  {
    id: "zh-CN",
    nativeLabel: "简体中文 (中国)",
    subtitle: "Chinese (Simplified)",
  },
  {
    id: "zh-TW",
    nativeLabel: "繁體中文 (台灣)",
    subtitle: "Chinese (Traditional)",
  },
];

export type EffortLevelId = "low" | "medium" | "high" | "max" | "ultracode";

export interface UiMessages {
  languageDialog: {
    title: string;
    closeAria: string;
  };
  userMenu: {
    settings: string;
    language: string;
    usage: string;
    profiles: string;
    close: string;
  };
  topbar: {
    home: string;
    newSession: string;
    showMarkdownSource: string;
    renderMarkdown: string;
    browserPreview: string;
    inspector: string;
    exportSession: string;
    browseSessions: string;
  };
  sidebar: {
    sessionsTitle: string;
    newSession: string;
    pinned: string;
    answerQuestions: string;
    noRecentSessions: string;
    untitledSession: string;
    savedStatus: string;
    viewAll: string;
    searchTitle: string;
    searchPlaceholder: string;
    noMatchingSessions: string;
    browseAllSessions: string;
    memoryTitle: string;
    checkpointsTitle: string;
    observeTitle: string;
    globalStore: string;
    twoPhase: string;
    memoryDesc: string;
    openMemory: string;
    mcpTitle: string;
    workspaceBridges: string;
    noMcpActive: string;
    mcpActiveCount: (n: number) => string;
    manageMcp: string;
    exportTitle: string;
    exportDesc: string;
    exportSession: string;
    browseToExport: string;
    customizeTitle: string;
    customizeGeneral: string;
    customizeProfiles: string;
    customizePermissions: string;
    customizeModules: string;
    customizeUsage: string;
  };
  home: {
    greetings: {
      morning: string[];
      afternoon: string[];
      evening: string[];
      night: string[];
      anytime: string[];
    };
    fallbackName: string;
    projectOrFolder: string;
    ideasForYou: string;
    ideaSummarize: string;
    ideaAuditMcp: string;
    ideaCustomize: string;
    browserNew: string;
    configIncomplete: string;
    configFallback: string;
    historyOmitted: string;
    loadingRuntime: string;
    streaming: string;
    copied: string;
    retryPrompt: string;
    editMessage: string;
    editMessageMediaBlocked: string;
    copyMessage: string;
    exportShare: string;
    branchUnsupported: string;
    collapseActivity: string;
    activityCollapsed: (thoughts: number, tools: number) => string;
  };
  workspacePicker: {
    title: string;
    currentSection: string;
    recentsSection: string;
    empty: string;
    openOther: string;
    newSessionsHint: string;
    sessionHint: string;
    activeSessionHint: string;
    remove: string;
    browseTitle: string;
    closeAria: string;
  };
  composer: {
    placeholderApproval: string;
    placeholderActive: string;
    placeholderHome: string;
    placeholderDefault: string;
    commandsHeader: string;
    cmdModel: string;
    cmdMode: string;
    cmdPermission: string;
    cmdCompact: string;
    cmdExport: string;
    cmdSessions: string;
    cmdMemory: string;
    cmdMcp: string;
    addFilesOrPhotos: string;
    addFolder: string;
    enterPathManually: string;
    skills: string;
    connectors: string;
    addPlugins: string;
    modelProfileHeader: string;
    manageProfiles: string;
    stagePathPlaceholder: string;
    stageBtn: string;
    messagePreview: string;
    attach: string;
    webSearch: string;
    compact: string;
    pausedApproval: string;
    steer: string;
    queue: string;
    queuedPrompt: string;
    editAttachmentHint: string;
    compactionQueued: string;
    mentionHeader: string;
    mentionEmpty: string;
    mentionSkill: string;
    mentionPlugin: string;
    mentionMcp: string;
    dropHint: string;
    hintEnter: string;
    hintShiftEnter: string;
    hintTab: string;
    hintEsc: string;
  };
  inspector: {
    runtime: string;
    profile: string;
    model: string;
    sandbox: string;
    workspace: string;
    unset: string;
    contextWindow: string;
    contextEmpty: string;
    freeSpace: string;
    activeSkills: (n: number) => string;
    tasks: string;
    noActiveTasks: string;
    outputs: string;
    outputsAndRecent: string;
    noSavedSessions: string;
  };
  settings: {
    navGeneral: string;
    navUsage: string;
    navProfiles: string;
    navPermissions: string;
    navModules: string;
    navExperimental: string;
    navMcp: string;
    navMemory: string;
    navCheckpoints: string;
    navObserve: string;
    navExport: string;
    titleObserve: string;
    titleUsage: string;
    titleProfiles: string;
    titlePermissions: string;
    titleModules: string;
    titleExperimental: string;
    titleGeneral: string;
    usageSubtitle: string;
    tokensUnit: string;
    inputLabel: string;
    outputLabel: string;
    cacheReadLabel: string;
    inputLower: string;
    outputLower: string;
    cacheReadLower: string;
    totalLower: string;
    tokensPerDay: string;
    today: string;
    windowLabel: (r: string) => string;
    liveSession: string;
    idle: string;
    purposeExecution: string;
    purposeReview: string;
    purposeCompaction: string;
    runsLabel: string;
    usageLoading: string;
    usageEmpty: string;
    usageEstimated: string;
    workspaceDir: string;
    browse: string;
    apply: string;
    languageLabel: string;
    profileLabel: string;
    avatarLabel: string;
    changeAvatar: string;
    resetAvatar: string;
    nicknameLabel: string;
    nicknameHint: string;
    globalPromptLabel: string;
    globalPromptHint: (path: string) => string;
    savePrompt: string;
    promptSaved: string;
    modelProfile: string;
    thinkingEffort: string;
    sandboxBackend: string;
    autoCompact: string;
    on: string;
    off: string;
    triggerPlaceholder: string;
    setTrigger: string;
    workMode: string;
    allowBypassTitle: string;
    allowBypassDesc: string;
  };
  setup: {
    welcome: string;
    welcomeSubtitle: string;
    skipLabel: string;
    stepOf: (n: number, total: number) => string;
    stepLanguage: string;
    stepWorkspace: string;
    stepModel: string;
    stepPermissions: string;
    workspaceHint: string;
    browse: string;
    presets: {
      openai: string;
      anthropic: string;
      compatible: string;
      local: string;
    };
    profileName: string;
    contextWindow: string;
    baseUrl: string;
    modelName: string;
    apiKeyLabel: string;
    pasteKeyLabel: string;
    useEnvVarLabel: string;
    envVarNameLabel: string;
    apiKeyHint: string;
    noKeyNeeded: string;
    permAuto: string;
    permAutoHint: string;
    permManual: string;
    permManualHint: string;
    permBypass: string;
    permBypassHint: string;
    backLabel: string;
    continueLabel: string;
    finishLabel: string;
    applyingLabel: string;
    workspaceInputLabel: string;
    chooseWorkspaceTitle: string;
    dialogLabel: string;
  };
  sessionBrowser: {
    title: string;
    configChangedPrefix: string;
    configChangedSuffix: string;
    acceptAndResume: string;
    cancel: string;
    loading: string;
    emptyPage: string;
    active: string;
    current: string;
    resume: string;
    detailsHeader: string;
    project: string;
    profile: string;
    mode: string;
    status: string;
    selectToInspect: string;
    pageLabel: (p: number) => string;
    prev: string;
    next: string;
    workspaceFallback: string;
    filterAllVisibility: string;
    visibilityActive: string;
    visibilityArchived: string;
    archivedBadge: string;
    restoreBtn: string;
    emptyArchivedPage: string;
  };
  sessionMenu: {
    ariaLabel: string;
    archive: string;
    restore: string;
    export: string;
    delete: string;
    cancel: string;
    activeDisabledHint: string;
    deleteConfirmTitle: string;
    deleteConfirmBody: string;
    deleteConfirmWarning: string;
    deleteConfirmButton: string;
    deleting: string;
    deleteFailed: string;
  };
  mcpDialog: {
    title: string;
    configuredServers: string;
    noServers: string;
    enabled: string;
    disabled: string;
    storedCredentials: string;
    noCredentials: string;
    revoked: string;
    revoke: string;
    importTitle: string;
    importDesc: string;
    serverPlaceholder: string;
    envPlaceholder: string;
    scopesPlaceholder: string;
    approveScopesLabel: string;
    importBtn: string;
    revisionLabel: (rev: string) => string;
  };
  memoryDialog: {
    title: string;
    queryBtn: string;
    prepareTitle: string;
    preparePlaceholder: string;
    prepareBtn: string;
    discardBtn: string;
    confirmBtn: string;
    appliedMsg: (opId: string) => string;
    queryPlaceholder: string;
    operationSummary: (op: string, rev: string) => string;
  };
  checkpointsDialog: {
    title: string;
    noSessionHint: string;
    listHeader: (total: number) => string;
    empty: string;
    prevPage: string;
    nextPage: string;
    summaryMeta: (
      revision: number,
      label: string,
      files: number,
      bytes: string
    ) => string;
    diffBtn: string;
    restoreBtn: string;
    acceptBtn: string;
    noDiff: string;
    truncatedHint: string;
    createTitle: string;
    createPathsLabel: string;
    createPlaceholder: string;
    createBtn: string;
    approveFilesLabel: string;
    discardBtn: string;
    confirmBtn: string;
    appliedMsg: (opId: string) => string;
    operationSummary: (opId: string) => string;
    recoverTitle: string;
    recoverDesc: string;
    recoverBtn: string;
    recoverEmpty: string;
  };
  observeDialog: {
    title: string;
    noSessionHint: string;
    readOnlyHint: string;
    loading: string;
    viewUsage: string;
    viewTimeline: string;
    viewDiagnose: string;
    viewReport: string;
    runFilterLabel: string;
    runFilterPlaceholder: string;
    colRuns: string;
    colRequests: string;
    colTokens: string;
    colCost: string;
    colScope: string;
    colKey: string;
    colSteps: string;
    colFailedStep: string;
    colLastOk: string;
    colErrorCode: string;
    usageEmpty: string;
    timelineEmpty: string;
    timelineSummary: (steps: number, runs: number) => string;
    stepInput: string;
    stepOutput: string;
    runResult: string;
    reportMeta: (runId: string, steps: number) => string;
    reportEmpty: string;
  };
  exportDialog: {
    title: string;
    published: string;
    outputPathLabel: (ws: string) => string;
    browse: string;
    format: string;
    scope: string;
    scopeTranscript: string;
    scopeFull: string;
    includeTools: string;
    close: string;
    exporting: string;
    publishBtn: string;
    chooseLocation: string;
    resultSummary: (bytes: string, format: string) => string;
  };
  modulesPanel: {
    runtimeModules: string;
    noModules: string;
    enabled: string;
    disabled: string;
    extensionsHeader: (n: number) => string;
    noExtensions: string;
    jobsHeader: (n: number) => string;
    noJobs: string;
    stateLabel: string;
    cancel: string;
    jobFallback: string;
  };
  experimentalPanel: {
    header: string;
    subtitle: string;
    jsRepl: string;
    jsReplDesc: string;
    subagents: string;
    subagentsDesc: string;
    routing: string;
    routingDesc: string;
    codeIntel: string;
    codeIntelDesc: string;
    enabled: string;
    disabled: string;
    appliesNewSessions: string;
  };
  goals: {
    title: string;
    open: string;
    empty: string;
    create: string;
    objectiveLabel: string;
    objectivePlaceholder: string;
    acceptanceLabel: string;
    addCriterion: string;
    budgetAdvanced: string;
    createSubmit: string;
    back: string;
    refresh: string;
    stepsHeader: (n: number) => string;
    criteriaHeader: (n: number) => string;
    usageHeader: string;
    runsLabel: string;
    requestsLabel: string;
    toolsLabel: string;
    activeTimeLabel: string;
    tokensLabel: string;
    verifierBadge: string;
    verifierUnconfirmed: string;
    lastVerification: string;
    planAction: string;
    confirmAction: string;
    continueAction: string;
    startAction: string;
    pauseAction: string;
    resumeAction: string;
    cancelAction: string;
    verifyAction: string;
    resolveAction: string;
    replanAction: string;
    reportAction: string;
    setVerifierAction: string;
    busy: string;
    runningAction: (a: string) => string;
    failureLabel: string;
    waitLabel: (r: string) => string;
    updatedLabel: string;
    manualPermissionsBlocked: string;
    verifyTitle: string;
    verifyCriterionLabel: string;
    verifySummaryLabel: string;
    verifySummaryPlaceholder: string;
    verifySubmit: string;
    resolveTitle: string;
    resolveRetry: string;
    resolveComplete: string;
    verifierTitle: string;
    verifierArgvLabel: string;
    verifierArgvPlaceholder: string;
    verifierCwdLabel: string;
    verifierTimeoutLabel: string;
    verifierMaxOutputLabel: string;
    verifierClear: string;
    verifierSubmit: string;
    reportTitle: string;
    reportJson: string;
    reportMarkdown: string;
    reportLoading: string;
    stepDependencies: (ids: string) => string;
    confirmNeeded: string;
    statusDraft: string;
    statusReady: string;
    statusRunning: string;
    statusWaiting: string;
    statusPaused: string;
    statusBlocked: string;
    statusCompleted: string;
    statusFailed: string;
    statusCancelled: string;
    statusLimitReached: string;
    phasePlanning: string;
    phaseExecuting: string;
    phaseVerifying: string;
    phaseReplanning: string;
    phaseFinished: string;
    budgetMaxRuns: string;
    budgetMaxRequests: string;
    budgetMaxTools: string;
    budgetMaxActiveSeconds: string;
    budgetMaxTokens: string;
    budgetMaxReplans: string;
  };
  approval: {
    title: string;
    tool: string;
    action: string;
    call: string;
    workspace: string;
    pressPrefix: string;
    pressMid: string;
    pressSuffix: string;
    denyBtn: string;
    allowBtn: string;
  };
  clarification: {
    title: string;
    suggestedOptions: string;
    customAnswer: string;
    placeholder: string;
    submitBtn: string;
  };
  effort: {
    pillPrefix: string;
    header: string;
    faster: string;
    smarter: string;
    helpTip: string;
    ultracodeTitle: string;
    ultracodeDesc: string;
    levels: Record<EffortLevelId, { name: string; desc: string; warning?: string }>;
  };
  cards: {
    thinking: string;
    thinkingActive: string;
    thought: string;
    reasoning: string;
    autoCollapsed: string;
    truncated: string;
    empty: string;
    reasoningUnavailable: string;
    requested: string;
    running: string;
    error: string;
    done: string;
    tool: string;
    subagent: string;
    reviewPrefix: string;
    hunkCount: (n: number) => string;
    collapseDiff: string;
    expandDiff: (n: number) => string;
    requestHeader: string;
    outputHeader: string;
    attachmentsHeader: (n: number) => string;
  };
  updater: {
    available: (v: string) => string;
    current: (v: string) => string;
    downloading: string;
    downloadedInstalling: string;
    installedRestart: string;
    installingBtn: string;
    installRestartBtn: string;
  };
  appearance: {
    title: string;
    themeLabel: string;
    themeSystem: string;
    themeLight: string;
    themeDark: string;
    languageLabel: string;
    languageHint: string;
    fontSizeLabel: string;
    fontSizeSmall: string;
    fontSizeDefault: string;
    fontSizeLarge: string;
    convFontLabel: string;
    convFontDefault: string;
    convFontSerif: string;
    convFontSystem: string;
    reduceMotionLabel: string;
    reduceMotionDesc: string;
  };
  about: {
    title: string;
    productName: string;
    versionLabel: string;
    helperLabel: string;
    helperConnected: string;
    helperDisconnected: string;
    helperReconnecting: string;
    helperMeta: (pid: number | null, runs: number, clients: number) => string;
    checkUpdatesBtn: string;
    checkingUpdates: string;
    upToDate: string;
    updateAvailable: (v: string) => string;
    updateUnavailable: string;
    refreshHelperBtn: string;
  };
  extra: {
    themeAction: string;
    aboutAction: string;
    recentsTitle: string;
    moreCount: (n: number) => string;
    navAccount: string;
    navAppearance: string;
    titleAccount: string;
    titleAppearance: string;
    titleMcp: string;
    titleMemory: string;
    titleCheckpoints: string;
    titleExport: string;
    openMcpDialogBtn: string;
    openMemoryDialogBtn: string;
    openExportDialogBtn: string;
    exportUnavailableHint: string;
    checkpointsUnavailableHint: string;
    observeUnavailableHint: string;
    permAuto: string;
    permManual: string;
    permBypass: string;
    permBypassWarning: string;
    filterAllProjects: string;
    filterAllStatuses: string;
    statusActive: string;
    statusCompleted: string;
    statusFailed: string;
    reconnectBanner: string;
    reconnectBtn: string;
    searchOverlayTitle: string;
    searchOverlayPlaceholder: string;
    searchOverlayEmpty: string;
    pasteAction: string;
    mentionAction: string;
    slashAction: string;
    selectModelHeader: string;
    selectEffortHeader: string;
    thinkingDuration: (text: string) => string;
  };
  errors: {
    retry: string;
    openSettings: string;
    reconnect: string;
    viewDetails: string;
    hideDetails: string;
    errorCode: string;
    rateLimitTitle: string;
    rateLimitDescription: string;
    authTitle: string;
    authDescription: string;
    networkTitle: string;
    networkDescription: string;
    helperTitle: string;
    helperDescription: string;
    providerTitle: string;
    providerDescription: string;
    requestTitle: string;
    requestDescription: string;
    unknownTitle: string;
  };
  a11y: {
    toggleSidebar: string;
    collapseSidebar: string;
    expandSidebar: string;
    viewMode: string;
    renderedView: string;
    sourceView: string;
    switchOrBrowseSessions: string;
    workMode: string;
    permissionMode: string;
    queuedModeTip: (mode: string) => string;
    switchModeTip: (mode: string) => string;
    searchSessions: string;
    moreSessionActions: string;
    dismissError: string;
    addContextMenu: string;
    stageLocalAttachment: string;
    slashCommands: string;
    compactSessionHistory: string;
    cycleWorkMode: string;
    switchGuidanceMode: string;
    promptInput: string;
    attachmentPathInput: string;
    removeAttachment: (name: string) => string;
    sendPrompt: string;
    cancelRun: string;
    modelAndEffort: string;
    closeSettings: string;
    aboutEffort: string;
    effortSlider: string;
    setEffort: (name: string) => string;
    ultracodeToggle: string;
    approvalRegion: string;
    clarificationDialog: string;
    contextUsage: (pct: number) => string;
    contextTitle: (detail: string) => string;
    browserBack: string;
    browserForward: string;
    reloadPreview: string;
    openExternalSettings: string;
    closeSplitBrowser: string;
    userMenu: string;
    userMenuTitle: (profile: string) => string;
    toggleBypass: string;
    triggerTokens: string;
    closeDialog: string;
    closeInspector: string;
    openInspector: string;
    exportPathInput: string;
    workspaceFilter: string;
    statusFilter: string;
    visibilityFilter: string;
    copyMessage: string;
    sidebarNav: string;
    removeToolChip: (name: string) => string;
    closeImagePreview: string;
    dismissUpdater: string;
    closeExport: string;
    closeSessionBrowser: string;
    closeMcpDialog: string;
    closeMemoryDialog: string;
    closeCheckpointsDialog: string;
    closeObserveDialog: string;
    memoryQueryInput: string;
    memoryActionInput: string;
    mcpServerInput: string;
    mcpEnvInput: string;
    mcpScopesInput: string;
    searchOverlayClose: string;
    avatarUpload: string;
    nicknameInput: string;
  };
}

const MESSAGES: Record<LocaleId, UiMessages> = {
  "en-US": {
    languageDialog: {
      title: "Choose your language",
      closeAria: "Close language selector",
    },
    userMenu: {
      settings: "Settings",
      language: "Language",
      usage: "Usage analytics",
      profiles: "Model providers",
      close: "Close menu",
    },
    topbar: {
      home: "Home",
      newSession: "New session",
      showMarkdownSource: "Show markdown source",
      renderMarkdown: "Render markdown",
      browserPreview: "Browser preview",
      inspector: "Inspector",
      exportSession: "Export session…",
      browseSessions: "Browse sessions…",
    },
    sidebar: {
      sessionsTitle: "Sessions",
      newSession: "New session",
      pinned: "Pinned 1",
      answerQuestions: "Answer questions",
      noRecentSessions: "No recent sessions yet.",
      untitledSession: "Untitled session",
      savedStatus: "saved",
      viewAll: "View all",
      searchTitle: "Search",
      searchPlaceholder: "Search sessions…",
      noMatchingSessions: "No matching sessions.",
      browseAllSessions: "Browse all sessions…",
      memoryTitle: "Memory",
      checkpointsTitle: "Checkpoints",
      observeTitle: "Observe",
      globalStore: "Global store",
      twoPhase: "two-phase",
      memoryDesc:
        "Global memory entries persist across sessions and are injected into the system context.",
      openMemory: "Open memory",
      mcpTitle: "MCP & credentials",
      workspaceBridges: "Workspace bridges",
      noMcpActive: "No MCP servers active in current run.",
      mcpActiveCount: (n) =>
        `${n} MCP server${n > 1 ? "s" : ""} registered with host redaction.`,
      manageMcp: "Manage servers & credentials",
      exportTitle: "Export",
      exportDesc:
        "Export the current session as a Markdown handoff or JSON v1 archive.",
      exportSession: "Export session…",
      browseToExport: "Browse sessions to export",
      customizeTitle: "Customize",
      customizeGeneral: "General & preferences",
      customizeProfiles: "Model providers & profiles",
      customizePermissions: "Permissions & sandbox",
      customizeModules: "Modules & skills",
      customizeUsage: "Usage & tokens",
    },
    home: {
      greetings: {
        morning: [
          "Good morning, {name}.",
          "Morning, {name}.",
          "Rise and ship.",
        ],
        afternoon: [
          "Good afternoon, {name}.",
          "Afternoon, {name}.",
          "Hope the day's going well.",
        ],
        evening: [
          "Good evening, {name}.",
          "Evening, {name}.",
          "Winding down or ramping up?",
        ],
        night: [
          "Up late, {name}?",
          "Burning the midnight oil?",
          "Quiet hours. Good focus time.",
        ],
        anytime: [
          "You're here!",
          "Welcome back, {name}.",
          "Welcome, {name}.",
          "Good to see you, {name}.",
          "Hey, {name}.",
          "Let's build something.",
          "What are we making today?",
          "What would you like to work on in this project?",
          "What's on your mind today?",
          "What's on the agenda today?",
          "What's up next, {name}?",
          "Where should we begin?",
          "{name}, what can I do for you?",
          "Ready to dive in?",
          "Ready when you are.",
          "How can I help, {name}?",
          "How can I help you today?",
          "Yay, you're here!",
          "Hello hello!",
          "Oh! It's you.",
          "Psst… over here.",
          "You + me + a blinking cursor.",
          "Let's GO!",
        ],
      },
      fallbackName: "friend",
      projectOrFolder: "Project or folder",
      ideasForYou: "Ideas for you",
      ideaSummarize: "Summarize today's sessions into a handoff note",
      ideaAuditMcp: "Audit MCP servers and credential scopes",
      ideaCustomize: "Customize Soyo for this workspace",
      browserNew: "+ New",
      configIncomplete: "Configuration incomplete",
      configFallback: "Select or configure a profile first.",
      historyOmitted:
        "Earlier history omitted to stay within desktop restore window; full history remains on disk.",
      loadingRuntime: "Loading runtime state...",
      streaming: "streaming",
      copied: "Copied",
      retryPrompt: "Retry prompt",
      editMessage: "Edit message — forks the conversation to just before it",
      editMessageMediaBlocked:
        "Edit message — unavailable while earlier turns carry attachments or media",
      copyMessage: "Copy message",
      collapseActivity: "Collapse working activity",
      activityCollapsed: (thoughts, tools) =>
        `Working activity · ${thoughts} thoughts · ${tools} tool calls`,
      exportShare: "Export / share",
      branchUnsupported: "Branch session from this message (not yet supported by the runtime)",
    },
    workspacePicker: {
      title: "Workspaces",
      currentSection: "Current workspace",
      recentsSection: "Recent workspaces",
      empty: "No other workspaces yet. Workspaces you use will appear here.",
      openOther: "Open another workspace…",
      newSessionsHint: "New sessions will use the selected workspace.",
      sessionHint: "The current session moves to the selected workspace.",
      activeSessionHint:
        "Applies to the active session once its current run finishes.",
      remove: "Remove from list",
      browseTitle: "Choose workspace directory",
      closeAria: "Close workspace picker",
    },
    composer: {
      placeholderApproval: "Steer the run, or reply to approval above…",
      placeholderActive: "Steer the run, or press Esc / Stop…",
      placeholderHome: "How can I help you today?",
      placeholderDefault: "Type a message or / for commands…",
      commandsHeader: "Commands",
      cmdModel: "switch model profile",
      cmdMode: "change work mode — plan · build · code · work",
      cmdPermission: "auto · bypass permissions · manual approval",
      cmdCompact: "summarize context to free window space",
      cmdExport: "export session to markdown handoff",
      cmdSessions: "browse and restore sessions",
      cmdMemory: "view and edit workspace memory",
      cmdMcp: "manage MCP servers and credentials",
      addFilesOrPhotos: "Add files or photos",
      addFolder: "Add folder",
      enterPathManually: "Enter path manually",
      skills: "Skills",
      connectors: "Connectors",
      addPlugins: "Add plugins",
      modelProfileHeader: "Model profile",
      manageProfiles: "Manage profiles…",
      stagePathPlaceholder: "Local file path inside workspace or readable file...",
      stageBtn: "Stage",
      messagePreview: "Message preview",
      attach: "Attach",
      webSearch: "Web search",
      compact: "Compact",
      pausedApproval: "paused · approval required",
      steer: "Steer",
      queue: "Queue",
      queuedPrompt: "queued",
      editAttachmentHint:
        "Attachments from the original message are not carried over — re-attach them if needed.",
      compactionQueued: "compact queued",
      mentionHeader: "Reference a skill, plugin, or MCP server",
      mentionEmpty: "No matches",
      mentionSkill: "skill",
      mentionPlugin: "plugin",
      mentionMcp: "mcp",
      dropHint: "Drop files to attach",
      hintEnter: "Enter send",
      hintShiftEnter: "Shift+Enter newline",
      hintTab: "Empty Tab cycle mode",
      hintEsc: "Esc cancel",
    },
    inspector: {
      runtime: "Runtime",
      profile: "Profile",
      model: "Model",
      sandbox: "Sandbox",
      workspace: "Workspace",
      unset: "unset",
      contextWindow: "Context window",
      contextEmpty: "Context breakdown updates on model turns.",
      freeSpace: "Free space",
      activeSkills: (n) => `${n} active skill(s)`,
      tasks: "Tasks",
      noActiveTasks: "No active tasks.",
      outputs: "Outputs",
      outputsAndRecent: "Outputs & Recent",
      noSavedSessions: "No saved sessions.",
    },
    settings: {
      navGeneral: "General",
      navUsage: "Usage",
      navProfiles: "Model & profiles",
      navPermissions: "Permissions",
      navModules: "Modules",
      navExperimental: "Experimental",
      navMcp: "MCP & credentials",
      navMemory: "Memory",
      navCheckpoints: "Checkpoints",
      navObserve: "Observe",
      navExport: "Import & export",
      titleObserve: "Observe",
      titleUsage: "Usage & tokens",
      titleProfiles: "Model & profiles",
      titlePermissions: "Permissions & modes",
      titleModules: "Modules & extensions",
      titleExperimental: "Experimental features",
      titleGeneral: "Runtime & modules",
      usageSubtitle: "Token usage across sessions on this device",
      tokensUnit: "tokens",
      inputLabel: "Input",
      outputLabel: "Output",
      cacheReadLabel: "Cache read",
      inputLower: "input",
      outputLower: "output",
      cacheReadLower: "cache read",
      totalLower: "total",
      tokensPerDay: "Tokens per day",
      today: "Today",
      windowLabel: (r) => `Window: ${r}`,
      liveSession: "live session",
      idle: "idle",
      purposeExecution: "Execution",
      purposeReview: "Review",
      purposeCompaction: "Compaction",
      runsLabel: "runs",
      usageLoading: "Loading usage…",
      usageEmpty: "No recorded usage in this window",
      usageEstimated: "Includes estimated values",
      workspaceDir: "Workspace directory",
      browse: "Browse…",
      apply: "Apply",
      languageLabel: "Language",
      profileLabel: "Profile",
      avatarLabel: "Avatar",
      changeAvatar: "Change…",
      resetAvatar: "Reset",
      nicknameLabel: "Nickname",
      nicknameHint: "Shown in greetings; leave empty to use your account name.",
      globalPromptLabel: "Global instructions",
      globalPromptHint: (path: string) =>
        `Applies to every session in all workspaces. Saved to ${path}, not your project files.`,
      savePrompt: "Save",
      promptSaved: "Saved",
      modelProfile: "Model profile",
      thinkingEffort: "Thinking effort",
      sandboxBackend: "Sandbox backend",
      autoCompact: "Auto-compact",
      on: "On",
      off: "Off",
      triggerPlaceholder: "Optional exact token trigger (blank = % threshold)",
      setTrigger: "Set trigger",
      workMode: "Work mode",
      allowBypassTitle: "Allow bypass permissions mode",
      allowBypassDesc:
        "Bypass skips path checks, model review, and human confirmation. PLAN, explicit deny and hard backend limits still apply.",
    },
    setup: {
      welcome: "Welcome to Soyo",
      welcomeSubtitle: "Set up the essentials to get started",
      skipLabel: "Set up later",
      stepOf: (n, total) => `Step ${n} of ${total}`,
      stepLanguage: "Choose your language",
      stepWorkspace: "Pick a workspace directory",
      stepModel: "Connect a model provider",
      stepPermissions: "Choose a permission mode",
      workspaceHint: "Sessions and artifacts live under this directory.",
      browse: "Browse…",
      presets: {
        openai: "OpenAI",
        anthropic: "Anthropic",
        compatible: "Compatible",
        local: "Local",
      },
      profileName: "Profile name",
      contextWindow: "Context window",
      baseUrl: "API base URL",
      modelName: "Model",
      apiKeyLabel: "API key",
      pasteKeyLabel: "Paste key",
      useEnvVarLabel: "Use existing env var",
      envVarNameLabel: "Variable name",
      apiKeyHint:
        "Stored in the private helper env file (~/.soyo/env); config.toml only keeps the variable name.",
      noKeyNeeded:
        "This endpoint needs no API key — requests are sent without authentication.",
      permAuto: "Auto",
      permAutoHint: "Recommended — built-in checks still apply",
      permManual: "Manual approval",
      permManualHint: "Approve every tool call before it runs",
      permBypass: "Bypass permissions",
      permBypassHint: "No prompts — only hard backend limits apply",
      backLabel: "Back",
      continueLabel: "Continue",
      finishLabel: "Finish setup",
      applyingLabel: "Applying…",
      workspaceInputLabel: "Workspace directory",
      chooseWorkspaceTitle: "Choose workspace directory",
      dialogLabel: "Soyo setup",
    },
    sessionBrowser: {
      title: "Sessions & Project History",
      configChangedPrefix: "Profile settings changed since session",
      configChangedSuffix: "was saved. Confirm to resume with current configuration?",
      acceptAndResume: "Accept Config Change & Resume",
      cancel: "Cancel",
      loading: "Loading sessions...",
      emptyPage: "No sessions found on this page.",
      active: "active",
      current: "Current",
      resume: "Resume",
      detailsHeader: "Session Details",
      project: "Project",
      profile: "Profile",
      mode: "Mode",
      status: "Status",
      selectToInspect: "Select a session to inspect.",
      pageLabel: (p) => `Page ${p}`,
      prev: "Prev",
      next: "Next",
      workspaceFallback: "workspace",
      filterAllVisibility: "Active & archived",
      visibilityActive: "Active",
      visibilityArchived: "Archived",
      archivedBadge: "archived",
      restoreBtn: "Restore",
      emptyArchivedPage: "No archived sessions.",
    },
    sessionMenu: {
      ariaLabel: "Session actions",
      archive: "Archive",
      restore: "Restore",
      export: "Export",
      delete: "Delete",
      cancel: "Cancel",
      activeDisabledHint: "The active session cannot be archived or deleted",
      deleteConfirmTitle: "Delete session?",
      deleteConfirmBody:
        "This permanently deletes the session, its messages, runs and history from this device.",
      deleteConfirmWarning: "This cannot be undone.",
      deleteConfirmButton: "Delete permanently",
      deleting: "Deleting…",
      deleteFailed: "Delete failed; the session may be in use.",
    },
    mcpDialog: {
      title: "MCP Servers & Credentials (Redacted Metadata Only)",
      configuredServers: "Configured MCP Servers",
      noServers: "No MCP servers configured.",
      enabled: "Enabled",
      disabled: "Disabled",
      storedCredentials: "Stored Credential References",
      noCredentials: "No stored host credential references.",
      revoked: "revoked",
      revoke: "Revoke",
      importTitle: "Import Bearer Secret from Environment Variable",
      importDesc:
        "Plaintext tokens stay in host memory and private storage; enter only the environment variable name.",
      serverPlaceholder: "HTTP MCP server name",
      envPlaceholder: "Env var name (e.g. MCP_TOKEN)",
      scopesPlaceholder: "Optional comma-separated scopes",
      approveScopesLabel: "Explicitly approve endpoint & scopes",
      importBtn: "Import Reference",
      revisionLabel: (rev) => `rev ${rev}`,
    },
    memoryDialog: {
      title: "Global Memory Administration (Two-Phase Review)",
      queryBtn: "Query",
      prepareTitle: "Prepare Memory Mutation / Export",
      preparePlaceholder:
        "e.g. forget <fact_id> | correct <fact_id> <text> | export <path>",
      prepareBtn: "Prepare Review",
      discardBtn: "Discard",
      confirmBtn: "Confirm Apply",
      appliedMsg: (opId) => `Applied memory operation ${opId}`,
      queryPlaceholder: "list | search <query> | show <id> | sources | history",
      operationSummary: (op, rev) => `op: ${op} · rev: ${rev}`,
    },
    checkpointsDialog: {
      title: "Session Checkpoints (Two-Phase Review)",
      noSessionHint:
        "No session is selected; the newest session for this workspace is used.",
      listHeader: (total) => `Checkpoints (${total})`,
      empty: "No checkpoints yet for this session.",
      prevPage: "Prev",
      nextPage: "Next",
      summaryMeta: (revision, label, files, bytes) =>
        `rev ${revision} · ${label} · ${files} files · ${bytes}`,
      diffBtn: "Diff",
      restoreBtn: "Restore",
      acceptBtn: "Accept",
      noDiff: "No differences against the workspace.",
      truncatedHint: "Preview truncated; narrow the selection to see more.",
      createTitle: "Create checkpoint",
      createPathsLabel: "Workspace-relative paths",
      createPlaceholder: "paths/to/capture.ts, comma or newline separated",
      createBtn: "Create",
      approveFilesLabel: "Files to restore",
      discardBtn: "Discard",
      confirmBtn: "Confirm Apply",
      appliedMsg: (opId) => `Applied checkpoint operation ${opId}`,
      operationSummary: (opId) => `op: ${opId}`,
      recoverTitle: "Interrupted restores",
      recoverDesc:
        "Observed restore journals from an interrupted operation; outcomes are reported, never replayed.",
      recoverBtn: "Check",
      recoverEmpty: "No interrupted restore journals observed.",
    },
    observeDialog: {
      title: "Observe",
      noSessionHint: "Open or resume a session to inspect its persisted records.",
      readOnlyHint:
        "Read-only projections of persisted records. Nothing is executed, written or sent.",
      loading: "Projecting…",
      viewUsage: "Usage",
      viewTimeline: "Timeline",
      viewDiagnose: "Diagnose",
      viewReport: "Report",
      runFilterLabel: "Run filter",
      runFilterPlaceholder: "run id (optional)",
      colRuns: "Runs",
      colRequests: "Requests",
      colTokens: "Input / output tokens",
      colCost: "Cost",
      colScope: "Scope",
      colKey: "Key",
      colSteps: "Steps",
      colFailedStep: "First failure",
      colLastOk: "Last healthy",
      colErrorCode: "Error code",
      usageEmpty: "No run metrics are persisted for this session.",
      timelineEmpty: "No steps are persisted for this session.",
      timelineSummary: (steps, runs) => `${steps} step(s) · ${runs} run(s)`,
      stepInput: "Input",
      stepOutput: "Output",
      runResult: "Run result",
      reportMeta: (runId, steps) => `run ${runId} · ${steps} step(s)`,
      reportEmpty: "No run is persisted in this session.",
    },
    exportDialog: {
      title: "Export Session Transcript",
      published: "Export published",
      outputPathLabel: (ws) => `Output File Path (relative to ${ws} or absolute)`,
      browse: "Browse…",
      format: "Format",
      scope: "Scope",
      scopeTranscript: "Transcript",
      scopeFull: "Full (with events/metrics)",
      includeTools: "Include tool arguments and result bodies",
      close: "Close",
      exporting: "Exporting...",
      publishBtn: "Publish Export",
      chooseLocation: "Choose output location",
      resultSummary: (bytes, format) => `${bytes} bytes · ${format}`,
    },
    modulesPanel: {
      runtimeModules: "Runtime Modules",
      noModules: "No module status available.",
      enabled: "Enabled",
      disabled: "Disabled",
      extensionsHeader: (n) => `Extensions & Project Discovery (${n})`,
      noExtensions: "No discovered rules, skills, or plugins in current workspace.",
      jobsHeader: (n) => `Background Jobs (${n})`,
      noJobs: "No background jobs recorded in active session.",
      stateLabel: "state",
      cancel: "Cancel",
      jobFallback: "job",
    },
      experimentalPanel: {
        header: "Experimental features",
        subtitle: "Opt-in capabilities under active development. Saved to config.toml; applies to newly created sessions.",
        jsRepl: "JavaScript REPL (js_repl)",
        jsReplDesc: "Sandboxed read-only JS orchestration; each bridged call still passes normal authorization and approval.",
        subagents: "Multi-agent subagents (F-09)",
        subagentsDesc: "Bounded parent-child subagent orchestration (max_depth = 1) with isolated worktrees and shared budgets.",
        routing: "Model routing & failover (F-16)",
        routingDesc: "Role-based multi-profile routing, transient pre-stream failover with circuit breaker, and opaque history policy.",
        codeIntel: "Project index & sandboxed LSP (F-17)",
        codeIntelDesc: "External SQLite symbol index with read-only sandboxed LSP diagnostics, references, and SHA-verified diff previews.",
        enabled: "Enabled",
        disabled: "Disabled",
        appliesNewSessions: "Applies to new sessions",
      },
      goals: {
        title: "Goals",
        open: "Goals",
        empty: "No Goals yet. Create one to plan and run durable multi-step work.",
        create: "New Goal",
        objectiveLabel: "Objective",
        objectivePlaceholder: "Describe the durable outcome to reach…",
        acceptanceLabel: "Acceptance criteria (manual evidence)",
        addCriterion: "Add criterion",
        budgetAdvanced: "Budget limits",
        createSubmit: "Create Goal",
        back: "Back",
        refresh: "Refresh",
        stepsHeader: (n: number) => `Steps (${n})`,
        criteriaHeader: (n: number) => `Acceptance criteria (${n})`,
        usageHeader: "Usage and budget",
        runsLabel: "Runs",
        requestsLabel: "Model requests",
        toolsLabel: "Tool calls",
        activeTimeLabel: "Active time",
        tokensLabel: "Tokens",
        verifierBadge: "verifier",
        verifierUnconfirmed: "unconfirmed",
        lastVerification: "Last verification",
        planAction: "Plan",
        confirmAction: "Confirm plan",
        continueAction: "Continue step",
        startAction: "Start (auto)",
        pauseAction: "Pause",
        resumeAction: "Resume",
        cancelAction: "Cancel Goal",
        verifyAction: "Verify criterion",
        resolveAction: "Resolve step",
        replanAction: "Replan",
        reportAction: "Report",
        setVerifierAction: "Set verifier",
        busy: "Working…",
        runningAction: (a: string) => `Running: ${a}`,
        failureLabel: "Failure",
        waitLabel: (r: string) => `Waiting: ${r}`,
        updatedLabel: "Updated",
        manualPermissionsBlocked: "Auto start requires auto or bypass permissions.",
        verifyTitle: "Verify acceptance criterion",
        verifyCriterionLabel: "Criterion",
        verifySummaryLabel: "Evidence summary",
        verifySummaryPlaceholder: "Describe the manual evidence for review…",
        verifySubmit: "Verify",
        resolveTitle: "Resolve unknown step outcome",
        resolveRetry: "Retry step",
        resolveComplete: "Mark completed",
        verifierTitle: "Step verifier command",
        verifierArgvLabel: "Command argv (one token per line)",
        verifierArgvPlaceholder: "e.g. cargo test -p app",
        verifierCwdLabel: "Working directory (optional)",
        verifierTimeoutLabel: "Timeout seconds",
        verifierMaxOutputLabel: "Max output bytes",
        verifierClear: "Clear verifier",
        verifierSubmit: "Save verifier",
        reportTitle: "Goal report",
        reportJson: "JSON",
        reportMarkdown: "Markdown",
        reportLoading: "Rendering report…",
        stepDependencies: (ids: string) => `Depends on: ${ids}`,
        confirmNeeded: "Plan requires explicit confirmation before execution.",
        statusDraft: "Draft",
        statusReady: "Ready",
        statusRunning: "Running",
        statusWaiting: "Waiting",
        statusPaused: "Paused",
        statusBlocked: "Blocked",
        statusCompleted: "Completed",
        statusFailed: "Failed",
        statusCancelled: "Cancelled",
        statusLimitReached: "Limit reached",
        phasePlanning: "Planning",
        phaseExecuting: "Executing",
        phaseVerifying: "Verifying",
        phaseReplanning: "Replanning",
        phaseFinished: "Finished",
        budgetMaxRuns: "Max runs",
        budgetMaxRequests: "Max model requests",
        budgetMaxTools: "Max tool calls",
        budgetMaxActiveSeconds: "Max active seconds",
        budgetMaxTokens: "Max tokens",
        budgetMaxReplans: "Max replans",
      },



    approval: {
      title: "Approval required",
      tool: "Tool",
      action: "Action",
      call: "Call",
      workspace: "Workspace",
      pressPrefix: "Press",
      pressMid: "to allow or",
      pressSuffix: "to deny",
      denyBtn: "Deny (N)",
      allowBtn: "Allow (Y)",
    },
    clarification: {
      title: "Clarification Needed",
      suggestedOptions: "Suggested Options",
      customAnswer: "Custom Answer",
      placeholder: "Type your response...",
      submitBtn: "Submit",
    },
    effort: {
      pillPrefix: "Effort",
      header: "Effort",
      faster: "Faster",
      smarter: "Smarter",
      helpTip:
        "Faster on the left, smarter on the right. Choose Ultracode to add dynamic workflows.",
      ultracodeTitle: "Ultracode",
      ultracodeDesc: "Standing dynamic-workflow orchestration for this session.",
      levels: {
        low: {
          name: "Low",
          desc: "Quick answers with minimal deliberation.",
        },
        medium: {
          name: "Medium",
          desc: "Balanced speed and reasoning for everyday tasks.",
        },
        high: {
          name: "High",
          desc: "Deeper reasoning for complex problems.",
        },
        max: {
          name: "Max",
          desc: "Maximum reasoning. Uses your limits faster.",
          warning:
            "Model thinks longer with Max effort and uses your limits faster than High.",
        },
        ultracode: {
          name: "Ultracode",
          desc: "Highest effort, plus dynamic workflows for this session.",
        },
      
},
    },
    cards: {
      thinking: "Thinking",
      thinkingActive: "Thinking…",
      thought: "Thought",
      reasoning: "reasoning",
      autoCollapsed: "auto-collapsed",
      truncated: "truncated",
      empty: "(empty)",
      reasoningUnavailable: "Reasoning trace unavailable or redacted.",
      requested: "requested",
      running: "running",
      error: "error",
      done: "done",
      tool: "tool",
      subagent: "subagent",
      reviewPrefix: "Review:",
      hunkCount: (n) => `${n} ${n === 1 ? "hunk" : "hunks"}`,
      collapseDiff: "Collapse diff preview ‹",
      expandDiff: (n) => `${n} lines hidden · expand ›`,
      requestHeader: "Request",
      outputHeader: "Output",
      attachmentsHeader: (n) => `Attachments (${n})`,
    },
    updater: {
      available: (v) => `Update available: v${v}`,
      current: (v) => `(current v${v})`,
      downloading: "Downloading...",
      downloadedInstalling: "Downloaded; installing...",
      installedRestart: "Update installed — restart Soyo to finish applying.",
      installingBtn: "Installing...",
      installRestartBtn: "Install & Restart",
    },
    appearance: {
      title: "Appearance",
      themeLabel: "Theme",
      themeSystem: "System",
      themeLight: "Light",
      themeDark: "Dark",
      languageLabel: "Language",
      languageHint: "Applies immediately across desktop controls and labels.",
      fontSizeLabel: "Message font size",
      fontSizeSmall: "13px Compact",
      fontSizeDefault: "14px Default",
      fontSizeLarge: "16px Large",
      convFontLabel: "Conversation font",
      convFontDefault: "Default sans",
      convFontSerif: "Serif (Source Serif 4)",
      convFontSystem: "System UI",
      reduceMotionLabel: "Reduce motion",
      reduceMotionDesc: "Disable transitions, loader animation, and Effort WebGL grid motion.",
    },
    about: {
      title: "About Soyo",
      productName: "Soyo Desktop",
      versionLabel: "Version",
      helperLabel: "Helper daemon",
      helperConnected: "Connected",
      helperDisconnected: "Disconnected",
      helperReconnecting: "Reconnecting…",
      helperMeta: (pid, runs, clients) =>
        `PID ${pid ?? "—"} · ${runs} active run(s) · ${clients} client(s)`,
      checkUpdatesBtn: "Check for updates",
      checkingUpdates: "Checking…",
      upToDate: "You're up to date.",
      updateAvailable: (v) => `Update v${v} available — use the banner above to install.`,
      updateUnavailable: "Update check unavailable in preview or offline environment.",
      refreshHelperBtn: "Refresh",
    },
    extra: {
      themeAction: "Theme",
      aboutAction: "About Soyo",
      recentsTitle: "Recents",
      moreCount: (n) => `+ ${n} more`,
      navAccount: "Account",
      navAppearance: "Appearance",
      titleAccount: "Account & instructions",
      titleAppearance: "Appearance & language",
      titleMcp: "MCP & credentials",
      titleMemory: "Global memory",
      titleCheckpoints: "Checkpoints",
      titleExport: "Import & export",
      openMcpDialogBtn: "Open MCP & credentials manager",
      openMemoryDialogBtn: "Open memory manager",
      openExportDialogBtn: "Open session exporter",
      exportUnavailableHint: "Start or resume a session first to export its transcript.",
      checkpointsUnavailableHint:
        "Start or resume a session first to manage its checkpoints.",
      observeUnavailableHint:
        "Start or resume a session first to inspect its usage, timeline and diagnosis.",
      permAuto: "Auto",
      permManual: "Manual approval",
      permBypass: "Bypass permissions",
      permBypassWarning: "Bypass permissions active: tools execute without confirmation",
      filterAllProjects: "All projects",
      filterAllStatuses: "All statuses",
      statusActive: "In progress",
      statusCompleted: "Completed",
      statusFailed: "Failed",
      reconnectBanner: "Helper connection interrupted. Reconnecting to daemon…",
      reconnectBtn: "Retry now",
      searchOverlayTitle: "Search sessions",
      searchOverlayPlaceholder: "Filter by session title, workspace, or content…",
      searchOverlayEmpty: "No matching sessions found.",
      pasteAction: "Paste path or media",
      mentionAction: "Insert @ mention",
      slashAction: "Insert / command",
      selectModelHeader: "Model profile",
      selectEffortHeader: "Reasoning effort",
      thinkingDuration: (text) => text,
    },
    errors: {
      retry: "Try again",
      openSettings: "Open settings",
      reconnect: "Reconnect",
      viewDetails: "View details",
      hideDetails: "Hide details",
      errorCode: "Error code",
      rateLimitTitle: "Usage limit reached",
      rateLimitDescription:
        "You've reached your usage limit. Try again after your limit resets.",
      authTitle: "Authentication failed",
      authDescription:
        "The provider rejected these credentials. Check your API key or sign in again in Settings.",
      networkTitle: "Connection problem",
      networkDescription:
        "Soyo couldn't reach the model provider. Check your network connection, then try again.",
      helperTitle: "Helper connection lost",
      helperDescription:
        "Soyo's background helper stopped responding. Reconnect to keep working.",
      providerTitle: "Model request failed",
      providerDescription:
        "The provider returned an error while handling this request. Try again in a moment.",
      requestTitle: "Request could not be completed",
      requestDescription:
        "This request can't be retried as-is. Review the details and adjust the prompt or model settings.",
      unknownTitle: "Something went wrong",
    },
    a11y: {
      toggleSidebar: "Toggle sidebar",
      collapseSidebar: "Collapse sidebar",
      expandSidebar: "Expand sidebar",
      viewMode: "View mode",
      renderedView: "Rendered conversation view",
      sourceView: "Markdown source view",
      switchOrBrowseSessions: "Switch or browse sessions",
      workMode: "Work mode",
      permissionMode: "Permission mode",
      queuedModeTip: (mode) => `Queued ${mode} for next turn`,
      switchModeTip: (mode) => `Switch to ${mode} mode`,
      searchSessions: "Search sessions",
      moreSessionActions: "More session actions",
      dismissError: "Dismiss error",
      addContextMenu: "Add context menu",
      stageLocalAttachment: "Stage local attachment",
      slashCommands: "Slash commands",
      compactSessionHistory: "Compact session history",
      cycleWorkMode: "Cycle work mode",
      switchGuidanceMode: "Switch run guidance mode (Steer / Queue)",
      promptInput: "Prompt input",
      attachmentPathInput: "Local attachment file path",
      removeAttachment: (name) => `Remove ${name}`,
      sendPrompt: "Send",
      cancelRun: "Stop",
      modelAndEffort: "Model profile and reasoning effort",
      closeSettings: "Close settings",
      aboutEffort: "About effort",
      effortSlider: "Effort slider",
      setEffort: (name) => `Set effort to ${name}`,
      ultracodeToggle: "Ultracode toggle",
      approvalRegion: "Approval required",
      clarificationDialog: "Clarification needed",
      contextUsage: (pct) => `Context usage ${pct}%`,
      contextTitle: (detail) => `Context: ${detail}`,
      browserBack: "Browser back",
      browserForward: "Browser forward",
      reloadPreview: "Reload preview",
      openExternalSettings: "Open external settings",
      closeSplitBrowser: "Close split browser",
      userMenu: "User menu",
      userMenuTitle: (profile) => `Account & Profile Menu (${profile})`,
      toggleBypass: "Toggle bypass permissions mode",
      triggerTokens: "Auto-compact trigger tokens",
      closeDialog: "Close dialog",
      closeInspector: "Close inspector",
      openInspector: "Open inspector",
      exportPathInput: "Export target path",
      workspaceFilter: "Filter sessions by project",
      statusFilter: "Filter sessions by status",
      visibilityFilter: "Filter sessions by archive state",
      copyMessage: "Copy",
      sidebarNav: "Primary navigation",
      removeToolChip: (name) => `Disable ${name}`,
      closeImagePreview: "Close image preview",
      dismissUpdater: "Dismiss update notification",
      closeExport: "Close export dialog",
      closeSessionBrowser: "Close session browser",
      closeMcpDialog: "Close MCP and credentials dialog",
      closeMemoryDialog: "Close memory dialog",
      closeCheckpointsDialog: "Close checkpoints dialog",
      closeObserveDialog: "Close observe dialog",
      memoryQueryInput: "Memory query command",
      memoryActionInput: "Memory action command",
      mcpServerInput: "MCP server name",
      mcpEnvInput: "Environment variable name",
      mcpScopesInput: "Credential scopes",
      searchOverlayClose: "Close search",
      avatarUpload: "Upload avatar image",
      nicknameInput: "Display nickname",
    },
  },
  "zh-CN": {
    languageDialog: {
      title: "选择语言",
      closeAria: "关闭语言选择",
    },
    userMenu: {
      settings: "设置",
      language: "语言",
      usage: "用量分析",
      profiles: "模型提供商",
      close: "关闭菜单",
    },
    topbar: {
      home: "主页",
      newSession: "新建会话",
      showMarkdownSource: "显示 Markdown 源码",
      renderMarkdown: "渲染 Markdown",
      browserPreview: "浏览器预览",
      inspector: "检查器",
      exportSession: "导出会话…",
      browseSessions: "浏览会话…",
    },
    sidebar: {
      sessionsTitle: "会话",
      newSession: "新建会话",
      pinned: "置顶 1",
      answerQuestions: "回答问题",
      noRecentSessions: "暂无最近会话。",
      untitledSession: "未命名会话",
      savedStatus: "已保存",
      viewAll: "查看全部",
      searchTitle: "搜索",
      searchPlaceholder: "搜索会话…",
      noMatchingSessions: "没有匹配的会话。",
      browseAllSessions: "浏览全部会话…",
      memoryTitle: "记忆",
      checkpointsTitle: "检查点",
      observeTitle: "观测",
      globalStore: "全局存储",
      twoPhase: "两阶段",
      memoryDesc: "全局记忆条目会在会话间持久保存，并注入系统上下文。",
      openMemory: "打开记忆管理",
      mcpTitle: "MCP 与凭据",
      workspaceBridges: "工作区桥接",
      noMcpActive: "当前运行没有激活的 MCP 服务器。",
      mcpActiveCount: (n) => `已注册 ${n} 个 MCP 服务器（宿主脱敏保护）。`,
      manageMcp: "管理服务器与凭据",
      exportTitle: "导出",
      exportDesc: "将当前会话导出为 Markdown 交接文档或 JSON v1 归档。",
      exportSession: "导出会话…",
      browseToExport: "选择要导出的会话",
      customizeTitle: "自定义",
      customizeGeneral: "常规与偏好设置",
      customizeProfiles: "模型提供商与配置",
      customizePermissions: "权限与沙箱",
      customizeModules: "模块与技能",
      customizeUsage: "用量与 Token",
    },
    home: {
      greetings: {
        morning: [
          "早上好，{name}。",
          "早安。",
          "新的一天，开始吧。",
        ],
        afternoon: [
          "下午好，{name}。",
          "午安。",
          "下午时光，慢慢来。",
        ],
        evening: [
          "晚上好，{name}。",
          "晚间好。",
          "收工还是继续？",
        ],
        night: [
          "夜深了，{name}。",
          "还在忙？",
          "深夜适合专注。",
        ],
        anytime: [
          "你来了！",
          "欢迎回来，{name}。",
          "欢迎，{name}。",
          "很高兴见到你，{name}。",
          "嗨，{name}。",
          "开始构建吧。",
          "今天做点什么？",
          "这个项目里想做点什么？",
          "今天在想什么？",
          "今天的议程是什么？",
          "接下来做什么，{name}？",
          "我们从哪里开始？",
          "准备好开始了？",
          "随时待命。",
          "随时可以开始。",
          "有什么可以帮你，{name}？",
          "今天有什么可以帮你？",
          "{name}，我能帮你做些什么？",
          "你来啦！",
          "嘿嘿，是你呀。",
          "等你好久啦。",
          "开工啦开工啦。",
          "今天也要加油喵。",
          "Let's GO!",
          "出发喽！",
          "加入游戏。",
        ],
      },
      fallbackName: "朋友",
      projectOrFolder: "项目或文件夹",
      ideasForYou: "为你推荐",
      ideaSummarize: "将今天的会话整理为交接笔记",
      ideaAuditMcp: "审计 MCP 服务器与凭据作用域",
      ideaCustomize: "为此工作区自定义 Soyo",
      browserNew: "+ 新建",
      configIncomplete: "配置不完整",
      configFallback: "请先选择或配置一个模型配置文件。",
      historyOmitted: "较早的历史记录已省略以控制恢复窗口大小；完整记录仍保存在磁盘中。",
      loadingRuntime: "正在加载运行时状态…",
      streaming: "流式输出中",
      copied: "已复制",
      retryPrompt: "重试提示词",
      editMessage: "编辑消息——对话将分叉回退到此消息之前",
      editMessageMediaBlocked:
        "编辑消息——更早的对话包含附件或媒体，暂无法分叉",
      copyMessage: "复制消息",
      collapseActivity: "一键收起思考与工具调用",
      activityCollapsed: (thoughts, tools) =>
        `工作过程已收起 · ${thoughts} 次思考 · ${tools} 次工具调用`,
      exportShare: "导出 / 分享",
      branchUnsupported: "从此消息创建会话分支（运行时暂不支持）",
    },
    workspacePicker: {
      title: "工作目录",
      currentSection: "当前工作目录",
      recentsSection: "最近使用的工作目录",
      empty: "暂无其他工作目录。你使用过的目录会显示在这里。",
      openOther: "打开其他工作目录…",
      newSessionsHint: "新会话将使用所选的工作目录。",
      sessionHint: "当前会话将迁移到所选的工作目录。",
      activeSessionHint: "将在当前运行结束后应用到当前会话。",
      remove: "从列表中移除",
      browseTitle: "选择工作目录",
      closeAria: "关闭工作目录选择器",
    },
    composer: {
      placeholderApproval: "引导当前运行，或在上方回复审批请求…",
      placeholderActive: "继续输入以引导运行，或按 Esc / 停止…",
      placeholderHome: "今天我可以帮你做些什么？",
      placeholderDefault: "输入消息，或输入 / 查看命令…",
      commandsHeader: "命令",
      cmdModel: "切换模型配置",
      cmdMode: "切换工作模式 — plan · build · code · work",
      cmdPermission: "auto · bypass permissions · 手动审批",
      cmdCompact: "压缩上下文以释放窗口空间",
      cmdExport: "导出会话为 Markdown 交接文档",
      cmdSessions: "浏览并恢复历史会话",
      cmdMemory: "查看并编辑工作区记忆",
      cmdMcp: "管理 MCP 服务器与凭据",
      addFilesOrPhotos: "添加文件或图片",
      addFolder: "添加文件夹",
      enterPathManually: "手动输入路径",
      skills: "技能",
      connectors: "连接器",
      addPlugins: "添加插件",
      modelProfileHeader: "模型配置",
      manageProfiles: "管理配置文件…",
      stagePathPlaceholder: "输入工作区内的本地路径或可读文件路径…",
      stageBtn: "暂存",
      messagePreview: "消息预览",
      attach: "附件",
      webSearch: "联网搜索",
      compact: "压缩",
      pausedApproval: "已暂停 · 等待审批",
      steer: "引导",
      queue: "排队",
      queuedPrompt: "已排队",
      editAttachmentHint: "原消息的附件不会自动恢复——如有需要请重新添加。",
      compactionQueued: "压缩已排队",
      mentionHeader: "引用 Skill、插件或 MCP 服务器",
      mentionEmpty: "无匹配项",
      mentionSkill: "技能",
      mentionPlugin: "插件",
      mentionMcp: "mcp",
      dropHint: "松开以附加文件",
      hintEnter: "Enter 发送",
      hintShiftEnter: "Shift+Enter 换行",
      hintTab: "空框 Tab 切模式",
      hintEsc: "Esc 取消",
    },
    inspector: {
      runtime: "运行时",
      profile: "配置",
      model: "模型",
      sandbox: "沙箱",
      workspace: "工作区",
      unset: "未设置",
      contextWindow: "上下文窗口",
      contextEmpty: "模型轮次执行后将更新上下文明细。",
      freeSpace: "剩余空间",
      activeSkills: (n) => `${n} 个激活的技能`,
      tasks: "任务",
      noActiveTasks: "暂无进行中的任务。",
      outputs: "输出文件",
      outputsAndRecent: "输出与最近会话",
      noSavedSessions: "暂无保存的会话。",
    },
    settings: {
      navGeneral: "常规",
      navUsage: "用量",
      navProfiles: "模型与配置",
      navPermissions: "权限",
      navModules: "模块",
      navExperimental: "实验性功能",
      navMcp: "MCP 与凭据",
      navMemory: "记忆",
      navCheckpoints: "检查点",
      navObserve: "观测",
      navExport: "导入与导出",
      titleObserve: "观测",
      titleUsage: "用量与 Token",
      titleProfiles: "模型与配置",
      titlePermissions: "权限与模式",
      titleModules: "模块与扩展",
      titleExperimental: "实验性功能",
      titleGeneral: "运行时与模块",
      usageSubtitle: "本设备所有会话的 Token 用量统计",
      tokensUnit: "tokens",
      inputLabel: "输入",
      outputLabel: "输出",
      cacheReadLabel: "缓存读取",
      inputLower: "输入",
      outputLower: "输出",
      cacheReadLower: "缓存读取",
      totalLower: "总计",
      tokensPerDay: "每日 Token 用量",
      today: "今天",
      windowLabel: (r) => `窗口范围：${r}`,
      liveSession: "活动会话",
      idle: "空闲",
      purposeExecution: "执行",
      purposeReview: "审查",
      purposeCompaction: "压缩",
      runsLabel: "次运行",
      usageLoading: "正在加载用量…",
      usageEmpty: "此时间范围内暂无用量记录",
      usageEstimated: "包含估算值",
      workspaceDir: "工作区目录",
      browse: "浏览…",
      apply: "应用",
      languageLabel: "界面语言",
      profileLabel: "个人资料",
      avatarLabel: "头像",
      changeAvatar: "更换…",
      resetAvatar: "重置",
      nicknameLabel: "昵称",
      nicknameHint: "显示在问候语中；留空则使用系统账户名。",
      globalPromptLabel: "全局提示词",
      globalPromptHint: (path: string) =>
        `对所有工作区的会话生效，保存到 ${path}，不修改项目内文件。`,
      savePrompt: "保存",
      promptSaved: "已保存",
      modelProfile: "模型配置",
      thinkingEffort: "思考强度",
      sandboxBackend: "沙箱后端",
      autoCompact: "自动压缩",
      on: "开启",
      off: "关闭",
      triggerPlaceholder: "可选精确 Token 触发阈值（留空则按百分比）",
      setTrigger: "设置阈值",
      workMode: "工作模式",
      allowBypassTitle: "允许跳过权限确认（bypass）",
      allowBypassDesc:
        "开启后将跳过路径检查、模型复核与人工确认；PLAN 只读限制、显式拒绝规则与底层硬隔离约束仍生效。",
    },
    setup: {
      welcome: "欢迎使用 Soyo",
      welcomeSubtitle: "完成基础设置后即可开始使用",
      skipLabel: "稍后设置",
      stepOf: (n, total) => `第 ${n} / ${total} 步`,
      stepLanguage: "选择界面语言",
      stepWorkspace: "选择工作区目录",
      stepModel: "连接模型提供商",
      stepPermissions: "选择权限模式",
      workspaceHint: "会话与产物将保存在此目录下。",
      browse: "浏览…",
      presets: {
        openai: "OpenAI",
        anthropic: "Anthropic",
        compatible: "兼容接口",
        local: "本地服务",
      },
      profileName: "配置名称",
      contextWindow: "上下文窗口",
      baseUrl: "API 基础地址",
      modelName: "模型",
      apiKeyLabel: "API 密钥",
      pasteKeyLabel: "粘贴密钥",
      useEnvVarLabel: "引用已有环境变量",
      envVarNameLabel: "变量名",
      apiKeyHint:
        "密钥保存在 helper 私有环境文件（~/.soyo/env）中，config.toml 只记录变量名。",
      noKeyNeeded: "该端点无需 API 密钥——请求将不携带认证信息。",
      permAuto: "自动",
      permAutoHint: "推荐——内置检查仍然生效",
      permManual: "手动批准",
      permManualHint: "每次工具调用执行前都需要批准",
      permBypass: "跳过权限确认",
      permBypassHint: "不再提示——仅底层硬性限制生效",
      backLabel: "上一步",
      continueLabel: "继续",
      finishLabel: "完成设置",
      applyingLabel: "应用中…",
      workspaceInputLabel: "工作区目录",
      chooseWorkspaceTitle: "选择工作区目录",
      dialogLabel: "Soyo 初始设置",
    },
    sessionBrowser: {
      title: "会话与项目历史",
      configChangedPrefix: "自会话",
      configChangedSuffix: "保存以来配置已变更，确认使用当前配置恢复吗？",
      acceptAndResume: "接受配置变更并恢复",
      cancel: "取消",
      loading: "正在加载会话…",
      emptyPage: "此页未找到会话。",
      active: "当前",
      current: "当前",
      resume: "恢复",
      detailsHeader: "会话详情",
      project: "项目",
      profile: "配置",
      mode: "模式",
      status: "状态",
      selectToInspect: "选择一个会话以查看详情。",
      pageLabel: (p) => `第 ${p} 页`,
      prev: "上一页",
      next: "下一页",
      workspaceFallback: "工作区",
      filterAllVisibility: "活动与已存档",
      visibilityActive: "活动",
      visibilityArchived: "已存档",
      archivedBadge: "已存档",
      restoreBtn: "恢复",
      emptyArchivedPage: "没有已存档的会话。",
    },
    sessionMenu: {
      ariaLabel: "会话操作",
      archive: "存档",
      restore: "恢复",
      export: "导出",
      delete: "删除",
      cancel: "取消",
      activeDisabledHint: "当前活动会话不能存档或删除",
      deleteConfirmTitle: "删除会话？",
      deleteConfirmBody: "这将从本设备永久删除该会话及其消息、运行记录与历史。",
      deleteConfirmWarning: "此操作无法撤销。",
      deleteConfirmButton: "永久删除",
      deleting: "正在删除…",
      deleteFailed: "删除失败，会话可能正在使用中。",
    },
    mcpDialog: {
      title: "MCP 服务器与凭据（仅脱敏元数据）",
      configuredServers: "已配置的 MCP 服务器",
      noServers: "暂未配置 MCP 服务器。",
      enabled: "已启用",
      disabled: "已禁用",
      storedCredentials: "已保存的凭据引用",
      noCredentials: "暂无已保存的主机凭据引用。",
      revoked: "已吊销",
      revoke: "吊销",
      importTitle: "从环境变量导入 Bearer 密钥",
      importDesc: "明文令牌仅保存在主机内存与私有存储中；此处只需填写环境变量名称。",
      serverPlaceholder: "HTTP MCP 服务器名称",
      envPlaceholder: "环境变量名（例如 MCP_TOKEN）",
      scopesPlaceholder: "可选逗号分隔的作用域列表",
      approveScopesLabel: "明确批准服务端点与权限作用域",
      importBtn: "导入凭据引用",
      revisionLabel: (rev) => `版本 ${rev}`,
    },
    memoryDialog: {
      title: "全局记忆管理（两阶段复核）",
      queryBtn: "查询",
      prepareTitle: "准备记忆变更 / 导出",
      preparePlaceholder:
        "例如 forget <fact_id> | correct <fact_id> <text> | export <path>",
      prepareBtn: "生成复核",
      discardBtn: "放弃",
      confirmBtn: "确认应用",
      appliedMsg: (opId) => `已应用记忆操作 ${opId}`,
      queryPlaceholder: "list | search <query> | show <id> | sources | history",
      operationSummary: (op, rev) => `操作：${op} · 版本：${rev}`,
    },
    checkpointsDialog: {
      title: "会话检查点（两阶段复核）",
      noSessionHint: "未选择会话；将使用该工作区最新的会话。",
      listHeader: (total) => `检查点（${total}）`,
      empty: "此会话还没有检查点。",
      prevPage: "上一页",
      nextPage: "下一页",
      summaryMeta: (revision, label, files, bytes) =>
        `版本 ${revision} · ${label} · ${files} 个文件 · ${bytes}`,
      diffBtn: "对比",
      restoreBtn: "恢复",
      acceptBtn: "采纳",
      noDiff: "与工作区无差异。",
      truncatedHint: "预览已截断；缩小选择范围可查看更多。",
      createTitle: "创建检查点",
      createPathsLabel: "工作区相对路径",
      createPlaceholder: "要捕获的路径，逗号或换行分隔",
      createBtn: "创建",
      approveFilesLabel: "要恢复的文件",
      discardBtn: "放弃",
      confirmBtn: "确认应用",
      appliedMsg: (opId) => `已应用检查点操作 ${opId}`,
      operationSummary: (opId) => `操作：${opId}`,
      recoverTitle: "被中断的恢复",
      recoverDesc: "观察到的被中断恢复操作日志；仅报告结果，绝不重放。",
      recoverBtn: "检查",
      recoverEmpty: "未观察到被中断的恢复日志。",
    },
    observeDialog: {
      title: "观测",
      noSessionHint: "打开或恢复会话后可查看其持久化记录。",
      readOnlyHint: "对持久化记录的只读投影，不执行、不写入、不发送任何内容。",
      loading: "正在投影…",
      viewUsage: "用量",
      viewTimeline: "时间线",
      viewDiagnose: "诊断",
      viewReport: "报告",
      runFilterLabel: "运行筛选",
      runFilterPlaceholder: "运行 ID（可选）",
      colRuns: "运行数",
      colRequests: "请求数",
      colTokens: "输入 / 输出 Token",
      colCost: "费用",
      colScope: "维度",
      colKey: "键",
      colSteps: "步骤数",
      colFailedStep: "首个失败",
      colLastOk: "最近健康",
      colErrorCode: "错误码",
      usageEmpty: "该会话没有持久化的运行指标。",
      timelineEmpty: "该会话没有持久化的步骤。",
      timelineSummary: (steps, runs) => `${steps} 步 · ${runs} 个运行`,
      stepInput: "输入",
      stepOutput: "输出",
      runResult: "运行结果",
      reportMeta: (runId, steps) => `运行 ${runId} · ${steps} 步`,
      reportEmpty: "该会话没有持久化的运行。",
    },
    exportDialog: {
      title: "导出会话记录",
      published: "导出已生成",
      outputPathLabel: (ws) => `输出文件路径（相对于 ${ws} 或绝对路径）`,
      browse: "浏览…",
      format: "格式",
      scope: "范围",
      scopeTranscript: "对话记录",
      scopeFull: "完整（含事件与指标）",
      includeTools: "包含工具参数与结果内容",
      close: "关闭",
      exporting: "正在导出…",
      publishBtn: "确认导出",
      chooseLocation: "选择输出位置",
      resultSummary: (bytes, format) => `${bytes} 字节 · ${format}`,
    },
    modulesPanel: {
      runtimeModules: "运行时模块",
      noModules: "暂无模块状态信息。",
      enabled: "已启用",
      disabled: "已禁用",
      extensionsHeader: (n) => `扩展与项目发现（${n}）`,
      noExtensions: "当前工作区未发现规则、技能或插件。",
      jobsHeader: (n) => `后台任务（${n}）`,
      noJobs: "当前活动会话没有后台任务记录。",
      stateLabel: "状态",
      cancel: "取消",
      jobFallback: "任务",
    },
      experimentalPanel: {
        header: "实验性功能",
        subtitle: "开发中的可选能力。开关写入 config.toml，作用于之后创建的会话。",
        jsRepl: "JavaScript REPL（js_repl）",
        jsReplDesc: "沙箱内只读 JS 编排；每次桥接调用仍走常规授权与审批。",
        subagents: "多 Agent 协作（subagents）",
        subagentsDesc: "受控父子 Agent 编排（max_depth = 1），支持独立工作树/目录副本与共享预算。",
        routing: "模型路由与容灾（F-16）",
        routingDesc: "按角色/模式多 Profile 路由、响应前瞬态故障切换与熔断冷却、显式跨协议历史迁移策略。",
        codeIntel: "项目索引与沙箱 LSP（F-17）",
        codeIntelDesc: "工作区外部 SQLite 符号索引与只读沙箱 LSP（跳转定义/引用/诊断与 SHA-256 校验补丁预览）。",
        enabled: "已启用",
        disabled: "已停用",
        appliesNewSessions: "对新会话生效",
      },
      goals: {
        title: "目标",
        open: "目标",
        empty: "还没有目标。创建目标以规划并执行持久的多步任务。",
        create: "新建目标",
        objectiveLabel: "目标描述",
        objectivePlaceholder: "描述要达成的持久结果…",
        acceptanceLabel: "验收标准（人工证据）",
        addCriterion: "添加标准",
        budgetAdvanced: "预算上限",
        createSubmit: "创建目标",
        back: "返回",
        refresh: "刷新",
        stepsHeader: (n: number) => `步骤（${n}）`,
        criteriaHeader: (n: number) => `验收标准（${n}）`,
        usageHeader: "用量与预算",
        runsLabel: "运行次数",
        requestsLabel: "模型请求",
        toolsLabel: "工具调用",
        activeTimeLabel: "活动时间",
        tokensLabel: "Token",
        verifierBadge: "验证器",
        verifierUnconfirmed: "未确认",
        lastVerification: "最近验证",
        planAction: "生成计划",
        confirmAction: "确认计划",
        continueAction: "执行一步",
        startAction: "启动（自动）",
        pauseAction: "暂停",
        resumeAction: "恢复",
        cancelAction: "取消目标",
        verifyAction: "验证标准",
        resolveAction: "解决步骤",
        replanAction: "重规划",
        reportAction: "报告",
        setVerifierAction: "设置验证器",
        busy: "处理中…",
        runningAction: (a: string) => `执行中：${a}`,
        failureLabel: "失败",
        waitLabel: (r: string) => `等待：${r}`,
        updatedLabel: "更新于",
        manualPermissionsBlocked: "自动启动需要 auto 或 bypass 权限。",
        verifyTitle: "验证验收标准",
        verifyCriterionLabel: "标准",
        verifySummaryLabel: "证据摘要",
        verifySummaryPlaceholder: "描述供审查的人工证据…",
        verifySubmit: "验证",
        resolveTitle: "解决未知步骤结果",
        resolveRetry: "重试步骤",
        resolveComplete: "标记完成",
        verifierTitle: "步骤验证器命令",
        verifierArgvLabel: "命令 argv（每行一个参数）",
        verifierArgvPlaceholder: "例如 cargo test -p app",
        verifierCwdLabel: "工作目录（可选）",
        verifierTimeoutLabel: "超时秒数",
        verifierMaxOutputLabel: "最大输出字节",
        verifierClear: "清除验证器",
        verifierSubmit: "保存验证器",
        reportTitle: "目标报告",
        reportJson: "JSON",
        reportMarkdown: "Markdown",
        reportLoading: "正在生成报告…",
        stepDependencies: (ids: string) => `依赖：${ids}`,
        confirmNeeded: "计划需显式确认后才能执行。",
        statusDraft: "草稿",
        statusReady: "就绪",
        statusRunning: "运行中",
        statusWaiting: "等待",
        statusPaused: "已暂停",
        statusBlocked: "已阻塞",
        statusCompleted: "已完成",
        statusFailed: "失败",
        statusCancelled: "已取消",
        statusLimitReached: "已达上限",
        phasePlanning: "规划",
        phaseExecuting: "执行",
        phaseVerifying: "验证",
        phaseReplanning: "重规划",
        phaseFinished: "结束",
        budgetMaxRuns: "最大运行数",
        budgetMaxRequests: "最大模型请求",
        budgetMaxTools: "最大工具调用",
        budgetMaxActiveSeconds: "最大活动秒数",
        budgetMaxTokens: "最大 Token",
        budgetMaxReplans: "最大重规划",
      },

    approval: {
      title: "需要人工批准",
      tool: "工具",
      action: "操作",
      call: "调用",
      workspace: "工作区",
      pressPrefix: "按",
      pressMid: "允许，或按",
      pressSuffix: "拒绝",
      denyBtn: "拒绝 (N)",
      allowBtn: "允许 (Y)",
    },
    clarification: {
      title: "需要补充说明",
      suggestedOptions: "建议选项",
      customAnswer: "自定义回答",
      placeholder: "输入您的回复…",
      submitBtn: "提交",
    },
    effort: {
      pillPrefix: "思考强度",
      header: "思考强度",
      faster: "更快",
      smarter: "更深",
      helpTip: "向左更快速，向右更深入。选择 Ultracode 可启用会话级动态工作流。",
      ultracodeTitle: "Ultracode",
      ultracodeDesc: "为当前会话开启持续动态工作流编排。",
      levels: {
        low: {
          name: "低",
          desc: "几乎不加思考的快速回复。",
        },
        medium: {
          name: "中等",
          desc: "兼顾响应速度与日常推理能力。",
        },
        high: {
          name: "高",
          desc: "针对复杂问题进行更深入推理。",
        },
        max: {
          name: "极高",
          desc: "极限深度推理，将更快消耗额度。",
          warning: "选择极高强度时模型思考时间更长，用量额度消耗也比“高”更快。",
        },
        ultracode: {
          name: "Ultracode",
          desc: "最高思考强度，并为本次会话启用动态工作流。",
        },
      
},
    },
    cards: {
      thinking: "思考过程",
      thinkingActive: "正在思考…",
      thought: "已思考",
      reasoning: "推理中",
      autoCollapsed: "已自动折叠",
      truncated: "已截断",
      empty: "（空）",
      reasoningUnavailable: "推理追踪不可用或已脱敏。",
      requested: "已请求",
      running: "运行中",
      error: "错误",
      done: "已完成",
      tool: "工具",
      subagent: "子代理",
      reviewPrefix: "复核：",
      hunkCount: (n) => `${n} 个变更块`,
      collapseDiff: "收起差异预览 ‹",
      expandDiff: (n) => `已隐藏 ${n} 行 · 展开 ›`,
      requestHeader: "请求参数",
      outputHeader: "输出结果",
      attachmentsHeader: (n) => `附件（${n}）`,
    },
    updater: {
      available: (v) => `发现可用更新：v${v}`,
      current: (v) => `（当前 v${v}）`,
      downloading: "正在下载…",
      downloadedInstalling: "下载完成，正在安装…",
      installedRestart: "更新已安装 — 请重启 Soyo 完成应用。",
      installingBtn: "正在安装…",
      installRestartBtn: "安装并重启",
    },
    appearance: {
      title: "外观",
      themeLabel: "主题",
      themeSystem: "跟随系统",
      themeLight: "浅色",
      themeDark: "深色",
      languageLabel: "界面语言",
      languageHint: "即时切换桌面端控件、标签与提示文案。",
      fontSizeLabel: "正文字号",
      fontSizeSmall: "13px 紧凑",
      fontSizeDefault: "14px 默认",
      fontSizeLarge: "16px 较大",
      convFontLabel: "对话字体",
      convFontDefault: "默认无衬线",
      convFontSerif: "衬线（Source Serif 4）",
      convFontSystem: "系统字体",
      reduceMotionLabel: "减弱动效",
      reduceMotionDesc: "关闭界面过渡、加载方块动画与 Effort 网格动态渲染。",
    },
    about: {
      title: "关于 Soyo",
      productName: "Soyo 桌面端",
      versionLabel: "版本",
      helperLabel: "helper 守护进程",
      helperConnected: "已连接",
      helperDisconnected: "未连接",
      helperReconnecting: "正在重连…",
      helperMeta: (pid, runs, clients) =>
        `PID ${pid ?? "—"} · ${runs} 个活动 Run · ${clients} 个客户端`,
      checkUpdatesBtn: "检查更新",
      checkingUpdates: "正在检查…",
      upToDate: "当前已是最新版本。",
      updateAvailable: (v) => `发现新版本 v${v} — 请使用顶部横幅安装。`,
      updateUnavailable: "预览或离线环境下无法检查更新。",
      refreshHelperBtn: "刷新状态",
    },
    extra: {
      themeAction: "主题",
      aboutAction: "关于 Soyo",
      recentsTitle: "最近会话",
      moreCount: (n) => `+ 还有 ${n} 条`,
      navAccount: "账户",
      navAppearance: "外观",
      titleAccount: "账户与全局指令",
      titleAppearance: "外观与语言",
      titleMcp: "MCP 与凭据",
      titleMemory: "全局记忆",
      titleCheckpoints: "检查点",
      titleExport: "导入与导出",
      openMcpDialogBtn: "打开 MCP 与凭据管理",
      openMemoryDialogBtn: "打开记忆管理",
      openExportDialogBtn: "打开会话导出",
      exportUnavailableHint: "请先创建或恢复一个会话再导出内容。",
      checkpointsUnavailableHint: "请先创建或恢复一个会话再管理其检查点。",
      observeUnavailableHint: "请先创建或恢复一个会话再查看其用量、时间线与诊断。",
      permAuto: "Auto",
      permManual: "Manual approval",
      permBypass: "Bypass permissions",
      permBypassWarning: "Bypass permissions 已启用：工具将跳过人工确认直接执行",
      filterAllProjects: "全部项目",
      filterAllStatuses: "全部状态",
      statusActive: "进行中",
      statusCompleted: "已完成",
      statusFailed: "失败",
      reconnectBanner: "helper 连接已断开，正在自动重连守护进程…",
      reconnectBtn: "立即重试",
      searchOverlayTitle: "搜索会话",
      searchOverlayPlaceholder: "按会话标题、项目路径或内容筛选…",
      searchOverlayEmpty: "没有找到匹配的会话。",
      pasteAction: "粘贴路径或媒体",
      mentionAction: "插入 @ 引用",
      slashAction: "插入 / 命令",
      selectModelHeader: "模型配置",
      selectEffortHeader: "思考强度",
      thinkingDuration: (text) => text,
    },
    errors: {
      retry: "重试",
      openSettings: "打开设置",
      reconnect: "重新连接",
      viewDetails: "查看详情",
      hideDetails: "收起详情",
      errorCode: "错误代码",
      rateLimitTitle: "已达到使用上限",
      rateLimitDescription: "已达到当前使用上限，请在额度重置后重试。",
      authTitle: "身份验证失败",
      authDescription:
        "模型提供方拒绝了当前凭据。请在设置中检查 API 密钥或重新登录。",
      networkTitle: "网络连接异常",
      networkDescription:
        "Soyo 无法连接到模型提供方。请检查网络连接后重试。",
      helperTitle: "Helper 连接已断开",
      helperDescription: "Soyo 后台 Helper 无响应，请重新连接后继续。",
      providerTitle: "模型请求失败",
      providerDescription:
        "模型提供方在处理该请求时返回了错误，请稍后重试。",
      requestTitle: "请求无法完成",
      requestDescription:
        "该请求无法按原样重试。请查看详情并调整提示词或模型设置。",
      unknownTitle: "出现未知错误",
    },
    a11y: {
      toggleSidebar: "切换侧栏",
      collapseSidebar: "收起侧栏",
      expandSidebar: "展开侧栏",
      viewMode: "视图模式",
      renderedView: "Markdown 渲染视图",
      sourceView: "Markdown 源码视图",
      switchOrBrowseSessions: "切换或浏览会话",
      workMode: "工作模式",
      permissionMode: "权限模式",
      queuedModeTip: (mode) => `下一轮将切换至 ${mode}`,
      switchModeTip: (mode) => `切换到 ${mode} 模式`,
      searchSessions: "搜索会话",
      moreSessionActions: "更多会话操作",
      dismissError: "关闭错误提示",
      addContextMenu: "打开操作菜单",
      stageLocalAttachment: "暂存本地附件",
      slashCommands: "斜杠命令",
      compactSessionHistory: "压缩会话历史",
      cycleWorkMode: "轮换工作模式",
      switchGuidanceMode: "切换运行引导方式（转向 / 排队）",
      promptInput: "消息输入框",
      attachmentPathInput: "本地附件路径",
      removeAttachment: (name) => `移除 ${name}`,
      sendPrompt: "发送",
      cancelRun: "停止",
      modelAndEffort: "模型与思考强度",
      closeSettings: "关闭设置",
      aboutEffort: "关于思考强度",
      effortSlider: "思考强度滑块",
      setEffort: (name) => `将思考强度设为 ${name}`,
      ultracodeToggle: "切换 Ultracode",
      approvalRegion: "需要人工批准",
      clarificationDialog: "需要澄清输入",
      contextUsage: (pct) => `上下文占用 ${pct}%`,
      contextTitle: (detail) => `上下文：${detail}`,
      browserBack: "浏览器后退",
      browserForward: "浏览器前进",
      reloadPreview: "重新加载预览",
      openExternalSettings: "打开设置",
      closeSplitBrowser: "关闭分屏浏览器",
      userMenu: "用户菜单",
      userMenuTitle: (profile) => `账户与配置菜单（${profile}）`,
      toggleBypass: "切换 Bypass permissions 模式",
      triggerTokens: "自动压缩触发阈值 Token 数",
      closeDialog: "关闭对话框",
      closeInspector: "关闭检查器",
      openInspector: "打开检查器",
      exportPathInput: "导出目标路径",
      workspaceFilter: "按项目筛选会话",
      statusFilter: "按状态筛选会话",
      visibilityFilter: "按存档状态筛选会话",
      copyMessage: "复制",
      sidebarNav: "主导航",
      removeToolChip: (name) => `停用 ${name}`,
      closeImagePreview: "关闭图片预览",
      dismissUpdater: "忽略更新提示",
      closeExport: "关闭导出对话框",
      closeSessionBrowser: "关闭会话浏览器",
      closeMcpDialog: "关闭 MCP 与凭据窗口",
      closeMemoryDialog: "关闭记忆管理窗口",
      closeCheckpointsDialog: "关闭检查点窗口",
      closeObserveDialog: "关闭观测窗口",
      memoryQueryInput: "记忆查询命令",
      memoryActionInput: "记忆操作命令",
      mcpServerInput: "MCP 服务器名称",
      mcpEnvInput: "环境变量名",
      mcpScopesInput: "凭据作用域",
      searchOverlayClose: "关闭搜索",
      avatarUpload: "上传头像图片",
      nicknameInput: "显示昵称",
    },
  },
  "zh-TW": {
    languageDialog: {
      title: "選擇語言",
      closeAria: "關閉語言選擇",
    },
    userMenu: {
      settings: "設定",
      language: "語言",
      usage: "用量分析",
      profiles: "模型供應商",
      close: "關閉選單",
    },
    topbar: {
      home: "首頁",
      newSession: "新增工作階段",
      showMarkdownSource: "顯示 Markdown 原始碼",
      renderMarkdown: "算繪 Markdown",
      browserPreview: "瀏覽器預覽",
      inspector: "檢查器",
      exportSession: "匯出工作階段…",
      browseSessions: "瀏覽工作階段…",
    },
    sidebar: {
      sessionsTitle: "工作階段",
      newSession: "新增工作階段",
      pinned: "釘選 1",
      answerQuestions: "回答問題",
      noRecentSessions: "尚無最近的工作階段。",
      untitledSession: "未命名工作階段",
      savedStatus: "已儲存",
      viewAll: "檢視全部",
      searchTitle: "搜尋",
      searchPlaceholder: "搜尋工作階段…",
      noMatchingSessions: "找不到相符的工作階段。",
      browseAllSessions: "瀏覽全部工作階段…",
      memoryTitle: "記憶",
      checkpointsTitle: "檢查點",
      observeTitle: "觀測",
      globalStore: "全域儲存區",
      twoPhase: "兩階段",
      memoryDesc: "全域記憶項目會在工作階段之間持續保存，並注入系統內容。",
      openMemory: "開啟記憶管理",
      mcpTitle: "MCP 與憑證",
      workspaceBridges: "工作區橋接器",
      noMcpActive: "目前執行中沒有啟用的 MCP 伺服器。",
      mcpActiveCount: (n) => `已註冊 ${n} 個 MCP 伺服器（主機去識別化保護）。`,
      manageMcp: "管理伺服器與憑證",
      exportTitle: "匯出",
      exportDesc: "將目前工作階段匯出為 Markdown 交接筆記或 JSON v1 封存檔。",
      exportSession: "匯出工作階段…",
      browseToExport: "選擇要匯出的工作階段",
      customizeTitle: "自訂",
      customizeGeneral: "一般與偏好設定",
      customizeProfiles: "模型供應商與設定檔",
      customizePermissions: "權限與沙箱",
      customizeModules: "模組與技能",
      customizeUsage: "用量與 Token",
    },
    home: {
      greetings: {
        morning: [
          "早安，{name}。",
          "早上好。",
          "新的一天，開始吧。",
        ],
        afternoon: [
          "午安，{name}。",
          "下午好。",
          "午後時光，慢慢來。",
        ],
        evening: [
          "晚上好，{name}。",
          "晚間好。",
          "收工還是繼續？",
        ],
        night: [
          "夜深了，{name}。",
          "還在忙？",
          "深夜適合專注。",
        ],
        anytime: [
          "你來了！",
          "歡迎回來，{name}。",
          "歡迎，{name}。",
          "很高興見到你，{name}。",
          "嗨，{name}。",
          "開始建構吧。",
          "今天做點什麼？",
          "這個專案裡想做點什麼？",
          "今天在想什麼？",
          "今天的議程是什麼？",
          "接下來做什麼，{name}？",
          "我們從哪裡開始？",
          "準備好開始了？",
          "隨時待命。",
          "隨時可以開始。",
          "有什麼可以幫你，{name}？",
          "今天有什麼可以幫你？",
          "{name}，我能幫你做些什麼？",
          "你來啦！",
          "嘿嘿，是你呀。",
          "等你好久啦。",
          "開工啦開工啦。",
          "今天也要加油喵。",
          "Let's GO!",
          "出發嘍！",
          "加入遊戲。",
        ],
      },
      fallbackName: "朋友",
      projectOrFolder: "專案或資料夾",
      ideasForYou: "為你推薦",
      ideaSummarize: "將今天的工作階段整理為交接筆記",
      ideaAuditMcp: "稽核 MCP 伺服器與憑證範圍",
      ideaCustomize: "為此工作區自訂 Soyo",
      browserNew: "+ 新增",
      configIncomplete: "設定不完整",
      configFallback: "請先選擇或設定一個模型設定檔。",
      historyOmitted: "較早的歷史紀錄已略過以維持還原效能；完整紀錄仍保留在磁碟上。",
      loadingRuntime: "正在載入執行階段狀態…",
      streaming: "串流輸出中",
      copied: "已複製",
      retryPrompt: "重試提示詞",
      editMessage: "編輯訊息——對話將分叉回退至此訊息之前",
      editMessageMediaBlocked:
        "編輯訊息——較早的對話包含附件或媒體，暫無法分叉",
      copyMessage: "複製訊息",
      collapseActivity: "一鍵收起思考與工具呼叫",
      activityCollapsed: (thoughts, tools) =>
        `工作過程已收起 · ${thoughts} 次思考 · ${tools} 次工具呼叫`,
      exportShare: "匯出 / 分享",
      branchUnsupported: "從此訊息建立分支（執行階段尚未支援）",
    },
    workspacePicker: {
      title: "工作目錄",
      currentSection: "目前工作目錄",
      recentsSection: "最近使用的工作目錄",
      empty: "尚無其他工作目錄。你使用過的目錄會顯示在這裡。",
      openOther: "開啟其他工作目錄…",
      newSessionsHint: "新工作階段將使用所選的工作目錄。",
      sessionHint: "目前的工作階段將移轉到所選的工作目錄。",
      activeSessionHint: "將在目前執行結束後套用到目前的工作階段。",
      remove: "從清單中移除",
      browseTitle: "選擇工作目錄",
      closeAria: "關閉工作目錄選擇器",
    },
    composer: {
      placeholderApproval: "引導目前執行，或在上方回覆核准請求…",
      placeholderActive: "繼續輸入以引導執行，或按 Esc / 停止…",
      placeholderHome: "今天需要什麼協助？",
      placeholderDefault: "輸入訊息，或輸入 / 檢視指令…",
      commandsHeader: "指令",
      cmdModel: "切換模型設定檔",
      cmdMode: "切換工作模式 — plan · build · code · work",
      cmdPermission: "auto · bypass permissions · 人工核准",
      cmdCompact: "摘要壓縮內容以釋放視窗空間",
      cmdExport: "將工作階段匯出為 Markdown 交接筆記",
      cmdSessions: "瀏覽並還原歷史工作階段",
      cmdMemory: "檢視與編輯工作區記憶",
      cmdMcp: "管理 MCP 伺服器與憑證",
      addFilesOrPhotos: "新增檔案或圖片",
      addFolder: "新增資料夾",
      enterPathManually: "手動輸入路徑",
      skills: "技能",
      connectors: "連接器",
      addPlugins: "新增外掛程式",
      modelProfileHeader: "模型設定檔",
      manageProfiles: "管理設定檔…",
      stagePathPlaceholder: "輸入工作區內的本機路徑或可讀檔案路徑…",
      stageBtn: "暫存",
      messagePreview: "訊息預覽",
      attach: "附件",
      webSearch: "網路搜尋",
      compact: "壓縮",
      pausedApproval: "已暫停 · 等待核准",
      steer: "引導",
      queue: "排程",
      queuedPrompt: "已排程",
      editAttachmentHint: "原訊息的附件不會自動帶回——如有需要請重新附加。",
      compactionQueued: "壓縮已排程",
      mentionHeader: "引用 Skill、外掛或 MCP 伺服器",
      mentionEmpty: "無符合項目",
      mentionSkill: "技能",
      mentionPlugin: "外掛",
      mentionMcp: "mcp",
      dropHint: "放開以附加檔案",
      hintEnter: "Enter 傳送",
      hintShiftEnter: "Shift+Enter 換行",
      hintTab: "空欄 Tab 切換模式",
      hintEsc: "Esc 取消",
    },
    inspector: {
      runtime: "執行階段",
      profile: "設定檔",
      model: "模型",
      sandbox: "沙箱",
      workspace: "工作區",
      unset: "未設定",
      contextWindow: "內容視窗",
      contextEmpty: "模型回合執行後將更新內容細項。",
      freeSpace: "剩餘空間",
      activeSkills: (n) => `${n} 個啟用的技能`,
      tasks: "任務",
      noActiveTasks: "目前無進行中任務。",
      outputs: "輸出檔案",
      outputsAndRecent: "輸出與最近工作階段",
      noSavedSessions: "尚無儲存的工作階段。",
    },
    settings: {
      navGeneral: "一般",
      navUsage: "用量",
      navProfiles: "模型與設定檔",
      navPermissions: "權限",
      navModules: "模組",
      navExperimental: "實驗性功能",
      navMcp: "MCP 與憑證",
      navMemory: "記憶",
      navCheckpoints: "檢查點",
      navObserve: "觀測",
      navExport: "匯入與匯出",
      titleObserve: "觀測",
      titleUsage: "用量與 Token",
      titleProfiles: "模型與設定檔",
      titlePermissions: "權限與模式",
      titleModules: "模組與擴充功能",
      titleExperimental: "實驗性功能",
      titleGeneral: "執行階段與模組",
      usageSubtitle: "此裝置上所有工作階段的 Token 用量統計",
      tokensUnit: "tokens",
      inputLabel: "輸入",
      outputLabel: "輸出",
      cacheReadLabel: "快取讀取",
      inputLower: "輸入",
      outputLower: "輸出",
      cacheReadLower: "快取讀取",
      totalLower: "總計",
      tokensPerDay: "每日 Token 用量",
      today: "今天",
      windowLabel: (r) => `視窗範圍：${r}`,
      liveSession: "作用中工作階段",
      idle: "閒置",
      purposeExecution: "執行",
      purposeReview: "審查",
      purposeCompaction: "壓縮",
      runsLabel: "次執行",
      usageLoading: "正在載入用量…",
      usageEmpty: "此時間範圍內暫無用量記錄",
      usageEstimated: "包含估算值",
      workspaceDir: "工作區目錄",
      browse: "瀏覽…",
      apply: "套用",
      languageLabel: "介面語言",
      profileLabel: "個人資料",
      avatarLabel: "頭像",
      changeAvatar: "更換…",
      resetAvatar: "重置",
      nicknameLabel: "暱稱",
      nicknameHint: "顯示在問候語中；留空則使用系統帳戶名。",
      globalPromptLabel: "全局提示詞",
      globalPromptHint: (path: string) =>
        `對所有工作區的工作階段生效，儲存到 ${path}，不會修改專案內檔案。`,
      savePrompt: "儲存",
      promptSaved: "已儲存",
      modelProfile: "模型設定檔",
      thinkingEffort: "思考強度",
      sandboxBackend: "沙箱後端",
      autoCompact: "自動壓縮",
      on: "開啟",
      off: "關閉",
      triggerPlaceholder: "選填精確 Token 觸發門檻（留白則採百分比）",
      setTrigger: "設定門檻",
      workMode: "工作模式",
      allowBypassTitle: "允許略過權限確認（bypass）",
      allowBypassDesc:
        "啟用後將略過路徑檢查、模型複核與人工確認；PLAN 唯讀限制、明確拒絕規則與底層硬隔離約束依然有效。",
    },
    setup: {
      welcome: "歡迎使用 Soyo",
      welcomeSubtitle: "完成基礎設定後即可開始使用",
      skipLabel: "稍後設定",
      stepOf: (n, total) => `第 ${n} / ${total} 步`,
      stepLanguage: "選擇介面語言",
      stepWorkspace: "選擇工作區目錄",
      stepModel: "連線模型供應商",
      stepPermissions: "選擇權限模式",
      workspaceHint: "工作階段與產出物將儲存在此目錄下。",
      browse: "瀏覽…",
      presets: {
        openai: "OpenAI",
        anthropic: "Anthropic",
        compatible: "相容介面",
        local: "本機服務",
      },
      profileName: "設定檔名稱",
      contextWindow: "上下文視窗",
      baseUrl: "API 基礎位址",
      modelName: "模型",
      apiKeyLabel: "API 金鑰",
      pasteKeyLabel: "貼上金鑰",
      useEnvVarLabel: "引用既有環境變數",
      envVarNameLabel: "變數名稱",
      apiKeyHint:
        "金鑰儲存在 helper 私有環境檔案（~/.soyo/env）中，config.toml 只記錄變數名稱。",
      noKeyNeeded: "此端點無需 API 金鑰——請求將不攜帶認證資訊。",
      permAuto: "自動",
      permAutoHint: "建議——內建檢查依然生效",
      permManual: "手動核准",
      permManualHint: "每次工具呼叫執行前都需要核准",
      permBypass: "略過權限確認",
      permBypassHint: "不再提示——僅底層硬性限制生效",
      backLabel: "上一步",
      continueLabel: "繼續",
      finishLabel: "完成設定",
      applyingLabel: "套用中…",
      workspaceInputLabel: "工作區目錄",
      chooseWorkspaceTitle: "選擇工作區目錄",
      dialogLabel: "Soyo 初始設定",
    },
    sessionBrowser: {
      title: "工作階段與專案歷史",
      configChangedPrefix: "自工作階段",
      configChangedSuffix: "儲存以來設定檔已變更，確定要使用目前設定繼續嗎？",
      acceptAndResume: "接受設定變更並復原",
      cancel: "取消",
      loading: "正在載入工作階段…",
      emptyPage: "此頁找不到工作階段。",
      active: "目前",
      current: "目前",
      resume: "復原",
      detailsHeader: "工作階段詳情",
      project: "專案",
      profile: "設定檔",
      mode: "模式",
      status: "狀態",
      selectToInspect: "選擇一個工作階段以檢視詳情。",
      pageLabel: (p) => `第 ${p} 頁`,
      prev: "上一頁",
      next: "下一頁",
      workspaceFallback: "工作區",
      filterAllVisibility: "使用中的與已封存",
      visibilityActive: "使用中",
      visibilityArchived: "已封存",
      archivedBadge: "已封存",
      restoreBtn: "還原",
      emptyArchivedPage: "沒有已封存的工作階段。",
    },
    sessionMenu: {
      ariaLabel: "工作階段操作",
      archive: "封存",
      restore: "還原",
      export: "匯出",
      delete: "刪除",
      cancel: "取消",
      activeDisabledHint: "使用中的工作階段無法封存或刪除",
      deleteConfirmTitle: "刪除工作階段？",
      deleteConfirmBody: "這會從此裝置永久刪除該工作階段及其訊息、執行記錄與歷史。",
      deleteConfirmWarning: "此操作無法復原。",
      deleteConfirmButton: "永久刪除",
      deleting: "正在刪除…",
      deleteFailed: "刪除失敗，工作階段可能正在使用中。",
    },
    mcpDialog: {
      title: "MCP 伺服器與憑證（僅去識別化中繼資料）",
      configuredServers: "已設定的 MCP 伺服器",
      noServers: "尚未設定 MCP 伺服器。",
      enabled: "已啟用",
      disabled: "已停用",
      storedCredentials: "已儲存的憑證參照",
      noCredentials: "尚無已儲存的主機憑證參照。",
      revoked: "已撤銷",
      revoke: "撤銷",
      importTitle: "從環境變數匯入 Bearer 密鑰",
      importDesc: "明文權杖僅保留於主機記憶體與私密儲存區；此處只需輸入環境變數名稱。",
      serverPlaceholder: "HTTP MCP 伺服器名稱",
      envPlaceholder: "環境變數名稱（例如 MCP_TOKEN）",
      scopesPlaceholder: "選填以逗號分隔的權限範圍",
      approveScopesLabel: "明確核准端點與權限範圍",
      importBtn: "匯入憑證參照",
      revisionLabel: (rev) => `版本 ${rev}`,
    },
    memoryDialog: {
      title: "全域記憶管理（兩階段複核）",
      queryBtn: "查詢",
      prepareTitle: "準備記憶變更 / 匯出",
      preparePlaceholder:
        "例如 forget <fact_id> | correct <fact_id> <text> | export <path>",
      prepareBtn: "準備複核",
      discardBtn: "捨棄",
      confirmBtn: "確認套用",
      appliedMsg: (opId) => `已套用記憶操作 ${opId}`,
      queryPlaceholder: "list | search <query> | show <id> | sources | history",
      operationSummary: (op, rev) => `操作：${op} · 版本：${rev}`,
    },
    checkpointsDialog: {
      title: "工作階段檢查點（兩階段複核）",
      noSessionHint: "未選取工作階段；將使用此工作區最新的工作階段。",
      listHeader: (total) => `檢查點（${total}）`,
      empty: "此工作階段尚無檢查點。",
      prevPage: "上一頁",
      nextPage: "下一頁",
      summaryMeta: (revision, label, files, bytes) =>
        `版本 ${revision} · ${label} · ${files} 個檔案 · ${bytes}`,
      diffBtn: "差異",
      restoreBtn: "還原",
      acceptBtn: "採用",
      noDiff: "與工作區無差異。",
      truncatedHint: "預覽已截斷；縮小選取範圍可查看更多。",
      createTitle: "建立檢查點",
      createPathsLabel: "工作區相對路徑",
      createPlaceholder: "要捕獲的路徑，以逗號或換行分隔",
      createBtn: "建立",
      approveFilesLabel: "要還原的檔案",
      discardBtn: "捨棄",
      confirmBtn: "確認套用",
      appliedMsg: (opId) => `已套用檢查點操作 ${opId}`,
      operationSummary: (opId) => `操作：${opId}`,
      recoverTitle: "被中斷的還原",
      recoverDesc: "觀察到的被中斷還原操作日誌；僅回報結果，絕不重播。",
      recoverBtn: "檢查",
      recoverEmpty: "未觀察到被中斷的還原日誌。",
    },
    observeDialog: {
      title: "觀測",
      noSessionHint: "開啟或恢復工作階段後可檢視其持久化紀錄。",
      readOnlyHint: "對持久化紀錄的唯讀投影，不執行、不寫入、不送出任何內容。",
      loading: "正在投影…",
      viewUsage: "用量",
      viewTimeline: "時間軸",
      viewDiagnose: "診斷",
      viewReport: "報告",
      runFilterLabel: "執行篩選",
      runFilterPlaceholder: "執行 ID（選填）",
      colRuns: "執行數",
      colRequests: "請求數",
      colTokens: "輸入 / 輸出 Token",
      colCost: "費用",
      colScope: "維度",
      colKey: "鍵",
      colSteps: "步驟數",
      colFailedStep: "首個失敗",
      colLastOk: "最近健康",
      colErrorCode: "錯誤碼",
      usageEmpty: "此工作階段沒有持久化的執行指標。",
      timelineEmpty: "此工作階段沒有持久化的步驟。",
      timelineSummary: (steps, runs) => `${steps} 步 · ${runs} 次執行`,
      stepInput: "輸入",
      stepOutput: "輸出",
      runResult: "執行結果",
      reportMeta: (runId, steps) => `執行 ${runId} · ${steps} 步`,
      reportEmpty: "此工作階段沒有持久化的執行。",
    },
    exportDialog: {
      title: "匯出工作階段紀錄",
      published: "匯出已發佈",
      outputPathLabel: (ws) => `輸出檔案路徑（相對於 ${ws} 或絕對路徑）`,
      browse: "瀏覽…",
      format: "格式",
      scope: "範圍",
      scopeTranscript: "對話紀錄",
      scopeFull: "完整（含事件與指標）",
      includeTools: "包含工具參數與結果內容",
      close: "關閉",
      exporting: "正在匯出…",
      publishBtn: "發佈匯出",
      chooseLocation: "選擇輸出位置",
      resultSummary: (bytes, format) => `${bytes} 位元組 · ${format}`,
    },
    modulesPanel: {
      runtimeModules: "執行階段模組",
      noModules: "尚無模組狀態資訊。",
      enabled: "已啟用",
      disabled: "已停用",
      extensionsHeader: (n) => `擴充功能與專案探索（${n}）`,
      noExtensions: "目前工作區未發現規則、技能或外掛程式。",
      jobsHeader: (n) => `背景任務（${n}）`,
      noJobs: "目前作用中工作階段沒有背景任務紀錄。",
      stateLabel: "狀態",
      cancel: "取消",
      jobFallback: "任務",
    },
      experimentalPanel: {
        header: "實驗性功能",
        subtitle: "開發中的可選能力。開關寫入 config.toml，套用至之後建立的會話。",
        jsRepl: "JavaScript REPL（js_repl）",
        jsReplDesc: "沙箱內唯讀 JS 編排；每次橋接呼叫仍走常規授權與審批。",
        subagents: "多 Agent 協作（subagents）",
        subagentsDesc: "受控父子 Agent 編排（max_depth = 1），支援獨立工作樹/目錄副本與共享預算。",
        routing: "模型路由與容災（F-16）",
        routingDesc: "依角色/模式多 Profile 路由、回應前暫態故障切換與熔斷冷卻，以及明確的跨協定歷史遷移策略。",
        codeIntel: "專案索引與沙盒 LSP（F-17）",
        codeIntelDesc: "工作區外部 SQLite 符號索引與唯讀沙盒 LSP（定義跳轉/引用/診斷與 SHA-256 校驗補丁預覽）。",
        enabled: "已啟用",
        disabled: "已停用",
        appliesNewSessions: "對新會話生效",
      },
      goals: {
        title: "目标",
        open: "目标",
        empty: "还沒有目标。建立目标以規劃并執行持久的多步任務。",
        create: "新建目标",
        objectiveLabel: "目標描述",
        objectivePlaceholder: "描述要达成的持久結果…",
        acceptanceLabel: "驗收標準（人工證據）",
        addCriterion: "新增標準",
        budgetAdvanced: "預算上限",
        createSubmit: "建立目标",
        back: "返回",
        refresh: "重新整理",
        stepsHeader: (n: number) => `步驟（${n}）`,
        criteriaHeader: (n: number) => `驗收標準（${n}）`,
        usageHeader: "用量与預算",
        runsLabel: "執行次數",
        requestsLabel: "模型請求",
        toolsLabel: "工具呼叫",
        activeTimeLabel: "活动時間",
        tokensLabel: "Token",
        verifierBadge: "驗證器",
        verifierUnconfirmed: "未確認",
        lastVerification: "最近驗證",
        planAction: "生成計畫",
        confirmAction: "確認計畫",
        continueAction: "執行一步",
        startAction: "啟動（自動）",
        pauseAction: "暫停",
        resumeAction: "恢復",
        cancelAction: "取消目标",
        verifyAction: "驗證標準",
        resolveAction: "解決步驟",
        replanAction: "重規劃",
        reportAction: "報告",
        setVerifierAction: "設定驗證器",
        busy: "處理中…",
        runningAction: (a: string) => `執行中：${a}`,
        failureLabel: "失敗",
        waitLabel: (r: string) => `等待：${r}`,
        updatedLabel: "更新于",
        manualPermissionsBlocked: "自動啟動需要 auto 或 bypass 權限。",
        verifyTitle: "驗證驗收標準",
        verifyCriterionLabel: "標準",
        verifySummaryLabel: "證據摘要",
        verifySummaryPlaceholder: "描述供審查的人工證據…",
        verifySubmit: "驗證",
        resolveTitle: "解決未知步驟結果",
        resolveRetry: "重試步驟",
        resolveComplete: "標記完成",
        verifierTitle: "步驟驗證器命令",
        verifierArgvLabel: "命令 argv（每行一个參數）",
        verifierArgvPlaceholder: "例如 cargo test -p app",
        verifierCwdLabel: "工作目錄（可選）",
        verifierTimeoutLabel: "逾時秒数",
        verifierMaxOutputLabel: "最大輸出位元組",
        verifierClear: "清除驗證器",
        verifierSubmit: "儲存驗證器",
        reportTitle: "目标報告",
        reportJson: "JSON",
        reportMarkdown: "Markdown",
        reportLoading: "正在產生報告…",
        stepDependencies: (ids: string) => `依賴：${ids}`,
        confirmNeeded: "計畫需明確確認后才能執行。",
        statusDraft: "草稿",
        statusReady: "就緒",
        statusRunning: "執行中",
        statusWaiting: "等待",
        statusPaused: "已暫停",
        statusBlocked: "已封鎖",
        statusCompleted: "已完成",
        statusFailed: "失敗",
        statusCancelled: "已取消",
        statusLimitReached: "已達上限",
        phasePlanning: "規劃",
        phaseExecuting: "執行",
        phaseVerifying: "驗證",
        phaseReplanning: "重規劃",
        phaseFinished: "結束",
        budgetMaxRuns: "最大執行数",
        budgetMaxRequests: "最大模型請求",
        budgetMaxTools: "最大工具呼叫",
        budgetMaxActiveSeconds: "最大活动秒数",
        budgetMaxTokens: "最大 Token",
        budgetMaxReplans: "最大重規劃",
      },

    approval: {
      title: "需要人工核准",
      tool: "工具",
      action: "動作",
      call: "呼叫",
      workspace: "工作區",
      pressPrefix: "按",
      pressMid: "允許，或按",
      pressSuffix: "拒絕",
      denyBtn: "拒絕 (N)",
      allowBtn: "允許 (Y)",
    },
    clarification: {
      title: "需要補充說明",
      suggestedOptions: "建議選項",
      customAnswer: "自訂回答",
      placeholder: "輸入您的回覆…",
      submitBtn: "送出",
    },
    effort: {
      pillPrefix: "思考強度",
      header: "思考強度",
      faster: "更快",
      smarter: "更深",
      helpTip: "向左較快速，向右更深入。選擇 Ultracode 可啟用工作階段動態工作流。",
      ultracodeTitle: "Ultracode",
      ultracodeDesc: "為此工作階段持續啟用動態工作流編排。",
      levels: {
        low: {
          name: "低",
          desc: "極簡思考的快速回覆。",
        },
        medium: {
          name: "中等",
          desc: "兼顧回應速度與日常推理能力。",
        },
        high: {
          name: "高",
          desc: "針對複雜問題進行更深入推理。",
        },
        max: {
          name: "極高",
          desc: "最高推理深度，將更快消耗額度。",
          warning: "使用極高強度時模型思考更久，額度消耗也比「高」更快。",
        },
        ultracode: {
          name: "Ultracode",
          desc: "最高思考強度，並為此工作階段啟用動態工作流。",
        },
      
},
    },
    cards: {
      thinking: "思考過程",
      thinkingActive: "正在思考…",
      thought: "已思考",
      reasoning: "推理中",
      autoCollapsed: "已自動摺疊",
      truncated: "已截斷",
      empty: "（空白）",
      reasoningUnavailable: "推理追蹤不可用或已去識別化。",
      requested: "已請求",
      running: "執行中",
      error: "錯誤",
      done: "已完成",
      tool: "工具",
      subagent: "子代理",
      reviewPrefix: "複核：",
      hunkCount: (n) => `${n} 個變更區塊`,
      collapseDiff: "收合差異預覽 ‹",
      expandDiff: (n) => `已隱藏 ${n} 行 · 展開 ›`,
      requestHeader: "請求參數",
      outputHeader: "輸出結果",
      attachmentsHeader: (n) => `附件（${n}）`,
    },
    updater: {
      available: (v) => `有可用更新：v${v}`,
      current: (v) => `（目前 v${v}）`,
      downloading: "正在下載…",
      downloadedInstalling: "下載完成，正在安裝…",
      installedRestart: "更新已安裝 — 請重新啟動 Soyo 完成套用。",
      installingBtn: "正在安裝…",
      installRestartBtn: "安裝並重啟",
    },
    appearance: {
      title: "外觀",
      themeLabel: "主題",
      themeSystem: "跟隨系統",
      themeLight: "淺色",
      themeDark: "深色",
      languageLabel: "介面語言",
      languageHint: "即時切換桌面端控制項、標籤與提示文案。",
      fontSizeLabel: "內文字級",
      fontSizeSmall: "13px 緊湊",
      fontSizeDefault: "14px 預設",
      fontSizeLarge: "16px 較大",
      convFontLabel: "對話字體",
      convFontDefault: "預設無襯線",
      convFontSerif: "襯線（Source Serif 4）",
      convFontSystem: "系統字體",
      reduceMotionLabel: "減少動態效果",
      reduceMotionDesc: "停用過場動畫、方塊載入動畫與 Effort 網格動態算繪。",
    },
    about: {
      title: "關於 Soyo",
      productName: "Soyo 桌面版",
      versionLabel: "版本",
      helperLabel: "helper 背景服務",
      helperConnected: "已連線",
      helperDisconnected: "未連線",
      helperReconnecting: "正在重新連線…",
      helperMeta: (pid, runs, clients) =>
        `PID ${pid ?? "—"} · ${runs} 個進行中 Run · ${clients} 個用戶端`,
      checkUpdatesBtn: "檢查更新",
      checkingUpdates: "正在檢查…",
      upToDate: "目前已是最新版本。",
      updateAvailable: (v) => `發現新版本 v${v} — 請從頂部橫幅安裝。`,
      updateUnavailable: "預覽或離線環境下無法檢查更新。",
      refreshHelperBtn: "重新整理",
    },
    extra: {
      themeAction: "主題",
      aboutAction: "關於 Soyo",
      recentsTitle: "最近工作階段",
      moreCount: (n) => `+ 還有 ${n} 筆`,
      navAccount: "帳戶",
      navAppearance: "外觀",
      titleAccount: "帳戶與全域指令",
      titleAppearance: "外觀與語言",
      titleMcp: "MCP 與憑證",
      titleMemory: "全域記憶",
      titleCheckpoints: "檢查點",
      titleExport: "匯入與匯出",
      openMcpDialogBtn: "開啟 MCP 與憑證管理",
      openMemoryDialogBtn: "開啟記憶管理",
      openExportDialogBtn: "開啟工作階段匯出",
      exportUnavailableHint: "請先建立或恢復工作階段再進行匯出。",
      checkpointsUnavailableHint: "請先建立或恢復工作階段再管理其檢查點。",
      observeUnavailableHint: "請先建立或恢復工作階段再檢視其用量、時間軸與診斷。",
      permAuto: "Auto",
      permManual: "Manual approval",
      permBypass: "Bypass permissions",
      permBypassWarning: "Bypass permissions 已啟用：工具將略過人工確認直接執行",
      filterAllProjects: "全部專案",
      filterAllStatuses: "全部狀態",
      statusActive: "進行中",
      statusCompleted: "已完成",
      statusFailed: "失敗",
      reconnectBanner: "helper 連線已中斷，正在自動重新連線…",
      reconnectBtn: "立即重試",
      searchOverlayTitle: "搜尋工作階段",
      searchOverlayPlaceholder: "依工作階段標題、專案路徑或內容篩選…",
      searchOverlayEmpty: "找不到相符的工作階段。",
      pasteAction: "貼上路徑或媒體",
      mentionAction: "插入 @ 提及",
      slashAction: "插入 / 指令",
      selectModelHeader: "模型設定檔",
      selectEffortHeader: "思考強度",
      thinkingDuration: (text) => text,
    },
    errors: {
      retry: "重試",
      openSettings: "開啟設定",
      reconnect: "重新連線",
      viewDetails: "查看詳情",
      hideDetails: "收起詳情",
      errorCode: "錯誤代碼",
      rateLimitTitle: "已達到使用上限",
      rateLimitDescription: "已達到目前的使用上限，請在額度重置後重試。",
      authTitle: "身分驗證失敗",
      authDescription:
        "模型提供者拒絕了目前憑證。請在設定中檢查 API 金鑰或重新登入。",
      networkTitle: "網路連線異常",
      networkDescription:
        "Soyo 無法連線到模型提供者。請檢查網路連線後重試。",
      helperTitle: "Helper 連線已中斷",
      helperDescription: "Soyo 背景 Helper 沒有回應，請重新連線後繼續。",
      providerTitle: "模型請求失敗",
      providerDescription:
        "模型提供者在處理此請求時發生錯誤，請稍後重試。",
      requestTitle: "請求無法完成",
      requestDescription:
        "此請求無法依原樣重試。請查看詳情並調整提示詞或模型設定。",
      unknownTitle: "發生未知錯誤",
    },
    a11y: {
      toggleSidebar: "切換側欄",
      collapseSidebar: "收合側欄",
      expandSidebar: "展開側欄",
      viewMode: "檢視模式",
      renderedView: "Markdown 算繪檢視",
      sourceView: "Markdown 原始碼檢視",
      switchOrBrowseSessions: "切換或瀏覽工作階段",
      workMode: "工作模式",
      permissionMode: "權限模式",
      queuedModeTip: (mode) => `下一輪將切換至 ${mode}`,
      switchModeTip: (mode) => `切換至 ${mode} 模式`,
      searchSessions: "搜尋工作階段",
      moreSessionActions: "更多工作階段操作",
      dismissError: "關閉錯誤通知",
      addContextMenu: "開啟動作選單",
      stageLocalAttachment: "暫存本機附件",
      slashCommands: "斜線指令",
      compactSessionHistory: "精簡工作階段歷史",
      cycleWorkMode: "輪換工作模式",
      switchGuidanceMode: "切換執行導引模式（轉向 / 排隊）",
      promptInput: "訊息輸入框",
      attachmentPathInput: "本機附件檔案路徑",
      removeAttachment: (name) => `移除 ${name}`,
      sendPrompt: "傳送",
      cancelRun: "停止",
      modelAndEffort: "模型與思考強度",
      closeSettings: "關閉設定",
      aboutEffort: "關於思考強度",
      effortSlider: "思考強度滑桿",
      setEffort: (name) => `將思考強度設為 ${name}`,
      ultracodeToggle: "切換 Ultracode",
      approvalRegion: "需要人工核准",
      clarificationDialog: "需要釐清輸入",
      contextUsage: (pct) => `內容視窗使用率 ${pct}%`,
      contextTitle: (detail) => `內容視窗：${detail}`,
      browserBack: "瀏覽器上一頁",
      browserForward: "瀏覽器下一頁",
      reloadPreview: "重新載入預覽",
      openExternalSettings: "開啟設定",
      closeSplitBrowser: "關閉分割瀏覽器",
      userMenu: "使用者選單",
      userMenuTitle: (profile) => `帳戶與設定檔選單（${profile}）`,
      toggleBypass: "切換 Bypass permissions 模式",
      triggerTokens: "自動精簡觸發閾值 Token 數",
      closeDialog: "關閉對話方塊",
      closeInspector: "關閉檢查器",
      openInspector: "開啟檢查器",
      exportPathInput: "匯出目標路徑",
      workspaceFilter: "依專案篩選工作階段",
      statusFilter: "依狀態篩選工作階段",
      visibilityFilter: "依封存狀態篩選工作階段",
      copyMessage: "複製",
      sidebarNav: "主導覽",
      removeToolChip: (name) => `停用 ${name}`,
      closeImagePreview: "關閉圖片預覽",
      dismissUpdater: "忽略更新提示",
      closeExport: "關閉匯出對話方塊",
      closeSessionBrowser: "關閉工作階段瀏覽器",
      closeMcpDialog: "關閉 MCP 與憑證視窗",
      closeMemoryDialog: "關閉記憶管理視窗",
      closeCheckpointsDialog: "關閉檢查點視窗",
      closeObserveDialog: "關閉觀測視窗",
      memoryQueryInput: "記憶查詢指令",
      memoryActionInput: "記憶操作指令",
      mcpServerInput: "MCP 伺服器名稱",
      mcpEnvInput: "環境變數名稱",
      mcpScopesInput: "憑證作用域",
      searchOverlayClose: "關閉搜尋",
      avatarUpload: "上傳頭像圖片",
      nicknameInput: "顯示暱稱",
    },
  },
};

export function getMessages(locale: LocaleId): UiMessages {
  return MESSAGES[locale] ?? MESSAGES[DEFAULT_LOCALE];
}

export function formatGreeting(
  template: string,
  name: string | null,
  fallbackName: string,
): string {
  return template.replaceAll("{name}", name?.trim() || fallbackName);
}

export function greetingCandidates(
  home: UiMessages["home"],
  name: string | null,
): string[] {
  const g = home.greetings;
  return [...g.morning, ...g.afternoon, ...g.evening, ...g.night, ...g.anytime].map(
    (tpl) => formatGreeting(tpl, name, home.fallbackName),
  );
}

export function pickGreeting(
  home: UiMessages["home"],
  name: string | null,
  now: Date = new Date(),
  rand: () => number = Math.random,
): string {
  const g = home.greetings;
  const pick = (arr: string[]): string =>
    arr[Math.floor(rand() * arr.length)] ?? arr[0] ?? "";
  const tpl =
    g.anytime.length > 0 && rand() < 0.15
      ? pick(g.anytime)
      : (() => {
          const h = now.getHours();
          if (h >= 5 && h < 12) return pick(g.morning);
          if (h >= 12 && h < 18) return pick(g.afternoon);
          if (h >= 18 && h < 23) return pick(g.evening);
          return pick(g.night);
        })();
  return formatGreeting(tpl, name, home.fallbackName);
}
