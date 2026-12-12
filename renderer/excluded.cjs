// Optional integration hooks in the desktop build have no backing AI service.
module.exports=Object.freeze({
    restorePendingBuiltinAIRequests() {},
    destroyAIEditor() {},
    mountBuiltinAIHistoryEntry() {},
    registerAiTab() {},
    getReasoningEffortOptions:()=>[],
    getBuiltinAIModels:()=>[],
    isBuiltinAIModelID:()=>false,
    subscribeBuiltinAIAccount:()=>()=>{},
    aiConfigApi:Object.freeze({}),
});
