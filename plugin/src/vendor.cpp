// OBSControl : expose les fonctions du plugin via CallVendorRequest (obs-websocket).
#include "plugin.hpp"

#include <media-io/video-io.h>
#include <obs-websocket-api.h>

#include <atomic>

namespace oc {

std::string requireString(obs_data_t *req, const char *key)
{
	const char *value = obs_data_get_string(req, key);
	if (!value || !*value)
		throw Error(std::string("Paramètre manquant : ") + key);
	return value;
}

namespace vendor {
namespace {

std::atomic<obs_websocket_vendor> g_vendor{nullptr};

void handleVersion(obs_data_t *, obs_data_t *res)
{
	obs_data_set_string(res, "pluginVersion", OC_VERSION);
	obs_data_set_int(res, "apiLevel", OC_API_LEVEL);
	obs_data_set_string(res, "obsVersion", obs_get_version_string());
}

struct Route {
	const char *name;
	Handler handler;
};

const Route kRoutes[] = {
	{"get_version", handleVersion},

	{"list_destinations", multistream::handleList},
	{"add_destination", multistream::handleAdd},
	{"update_destination", multistream::handleUpdate},
	{"remove_destination", multistream::handleRemove},
	{"set_destination_key", multistream::handleSetKey},
	{"start_destination", multistream::handleStart},
	{"stop_destination", multistream::handleStop},
	{"start_all", multistream::handleStartAll},
	{"stop_all", multistream::handleStopAll},
	{"get_main_stream", multistream::handleMainStream},

	{"list_source_kinds", introspect::handleSourceKinds},
	{"get_properties", introspect::handleProperties},
	{"list_encoders", introspect::handleEncoders},
	{"list_services", introspect::handleServices},
	{"list_outputs", introspect::handleOutputs},
	{"list_modules", introspect::handleModules},

	{"create_group", actions::handleCreateGroup},
	{"ungroup", actions::handleUngroup},
	{"set_item_advanced", actions::handleSetItemAdvanced},
	{"source_interact", actions::handleSourceInteract},
	{"set_source_deinterlace", actions::handleSetDeinterlace},
	{"frontend_action", actions::handleFrontendAction},
	{"tail_log", actions::handleTailLog},
};

// Toute exception doit s'arrêter ici : elle ne peut pas traverser le code C d'obs-websocket.
void dispatch(obs_data_t *req, obs_data_t *res, void *priv)
{
	auto handler = reinterpret_cast<Handler>(priv);
	try {
		handler(req, res);
		obs_data_set_bool(res, "ok", true);
	} catch (const std::exception &e) {
		obs_data_set_bool(res, "ok", false);
		obs_data_set_string(res, "error", e.what());
	} catch (...) {
		obs_data_set_bool(res, "ok", false);
		obs_data_set_string(res, "error", "Erreur interne du plugin.");
	}
}

} // namespace

void registerAll()
{
	obs_websocket_vendor vendor = obs_websocket_register_vendor(OC_VENDOR);
	if (!vendor) {
		oc_log(LOG_WARNING, "obs-websocket indisponible : API vendor désactivée");
		return;
	}

	for (const Route &route : kRoutes) {
		if (!obs_websocket_vendor_register_request(vendor, route.name, dispatch,
							   reinterpret_cast<void *>(route.handler)))
			oc_log(LOG_WARNING, "échec d'enregistrement de la requête %s", route.name);
	}
	g_vendor = vendor;
	oc_log(LOG_INFO, "API vendor « %s » enregistrée", OC_VENDOR);
}

void unregisterAll()
{
	obs_websocket_vendor vendor = g_vendor.exchange(nullptr);
	if (!vendor)
		return;
	for (const Route &route : kRoutes)
		obs_websocket_vendor_unregister_request(vendor, route.name);
}

void detach()
{
	g_vendor = nullptr;
}

void emit(const char *event, obs_data_t *data)
{
	obs_websocket_vendor vendor = g_vendor.load();
	if (!vendor)
		return;

	// Pendant l'arrêt d'OBS, obs-websocket peut déjà être déchargé et son proc_handler détruit :
	// l'appeler ferait planter OBS. obs_shutdown arrête la vidéo avant de décharger les modules,
	// ce qui donne un indicateur fiable, y compris depuis les threads de sortie.
	if (video_output_stopped(obs_get_video()))
		return;

	obs_websocket_vendor_emit_event(vendor, event, data);
}

} // namespace vendor
} // namespace oc
