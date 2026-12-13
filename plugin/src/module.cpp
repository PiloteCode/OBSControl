// OBSControl : point d'entrée du module OBS.
#include "plugin.hpp"

OBS_DECLARE_MODULE()
OBS_MODULE_USE_DEFAULT_LOCALE("obs-control", "en-US")
OBS_MODULE_AUTHOR("OBSControl")

const char *obs_module_name(void)
{
	return "OBSControl";
}

const char *obs_module_description(void)
{
	return obs_module_text("Module.Description");
}

static void onFrontendEvent(enum obs_frontend_event event, void *)
{
	oc::multistream::onFrontendEvent(event);

	switch (event) {
	case OBS_FRONTEND_EVENT_FINISHED_LOADING:
		oc::companion::launchIfConfigured();
		break;
	case OBS_FRONTEND_EVENT_EXIT:
		// L'ordre compte : plus aucun événement vers obs-websocket avant de couper les sorties.
		oc::vendor::unregisterAll();
		oc::multistream::shutdown();
		break;
	default:
		break;
	}
}

bool obs_module_load(void)
{
	oc::multistream::load();
	obs_frontend_add_event_callback(onFrontendEvent, nullptr);
	oc::companion::addToolsMenu();
	oc_log(LOG_INFO, "plugin chargé (version %s)", OC_VERSION);
	return true;
}

void obs_module_post_load(void)
{
	// obs-websocket n'expose son API qu'une fois chargé : d'où le post_load.
	oc::vendor::registerAll();
}

void obs_module_unload(void)
{
	obs_frontend_remove_event_callback(onFrontendEvent, nullptr);

	// Certaines fermetures (taskkill, fin de session Windows) ne passent jamais par
	// OBS_FRONTEND_EVENT_EXIT. C'est alors le dernier moment pour arrêter nos sorties,
	// avant qu'obs_free_data ne les détruise en déclenchant nos signaux.
	oc::vendor::detach();
	oc::multistream::shutdown();

	oc_log(LOG_INFO, "plugin déchargé");
}
