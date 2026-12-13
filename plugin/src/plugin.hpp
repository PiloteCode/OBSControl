// OBSControl : déclarations communes du plugin natif.
#pragma once

#include <obs-module.h>
#include <obs-frontend-api.h>
#include <obs.hpp>

#include <stdexcept>
#include <string>

#define OC_VERSION "1.0.0"
#define OC_VENDOR "obs-control"
#define OC_API_LEVEL 1

#define oc_log(level, format, ...) blog(level, "[obs-control] " format, ##__VA_ARGS__)

namespace oc {

// Erreur « métier » : son message est renvoyé tel quel au client WebSocket.
struct Error : std::runtime_error {
	using std::runtime_error::runtime_error;
};

// Signature commune de toutes les requêtes vendor.
using Handler = void (*)(obs_data_t *req, obs_data_t *res);

// Lit un paramètre texte obligatoire, lève Error s'il est absent ou vide.
std::string requireString(obs_data_t *req, const char *key);

namespace vendor {
void registerAll();
// Retire les requêtes : uniquement tant qu'obs-websocket est encore chargé.
void unregisterAll();
// Coupe tout lien avec obs-websocket sans l'appeler (il peut déjà être déchargé).
void detach();
// Diffuse un événement aux clients WebSocket abonnés (VendorEvent).
void emit(const char *event, obs_data_t *data);
} // namespace vendor

namespace secure {
// Chiffre avec DPAPI (lié à la session Windows) et encode en base64.
std::string protect(const std::string &plain);
std::string unprotect(const std::string &protectedValue);
} // namespace secure

namespace multistream {
void load();
void shutdown();
void onFrontendEvent(enum obs_frontend_event event);

void handleList(obs_data_t *req, obs_data_t *res);
void handleAdd(obs_data_t *req, obs_data_t *res);
void handleUpdate(obs_data_t *req, obs_data_t *res);
void handleRemove(obs_data_t *req, obs_data_t *res);
void handleSetKey(obs_data_t *req, obs_data_t *res);
void handleStart(obs_data_t *req, obs_data_t *res);
void handleStop(obs_data_t *req, obs_data_t *res);
void handleStartAll(obs_data_t *req, obs_data_t *res);
void handleStopAll(obs_data_t *req, obs_data_t *res);
void handleMainStream(obs_data_t *req, obs_data_t *res);
} // namespace multistream

namespace introspect {
void handleSourceKinds(obs_data_t *req, obs_data_t *res);
void handleProperties(obs_data_t *req, obs_data_t *res);
void handleEncoders(obs_data_t *req, obs_data_t *res);
void handleServices(obs_data_t *req, obs_data_t *res);
void handleOutputs(obs_data_t *req, obs_data_t *res);
void handleModules(obs_data_t *req, obs_data_t *res);
} // namespace introspect

namespace actions {
void handleCreateGroup(obs_data_t *req, obs_data_t *res);
void handleUngroup(obs_data_t *req, obs_data_t *res);
void handleSetItemAdvanced(obs_data_t *req, obs_data_t *res);
void handleSourceInteract(obs_data_t *req, obs_data_t *res);
void handleSetDeinterlace(obs_data_t *req, obs_data_t *res);
void handleFrontendAction(obs_data_t *req, obs_data_t *res);
void handleTailLog(obs_data_t *req, obs_data_t *res);
} // namespace actions

namespace companion {
void addToolsMenu();
void launchIfConfigured();
} // namespace companion

} // namespace oc
