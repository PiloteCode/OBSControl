// OBSControl : lien avec l'application de bureau (menu Outils et lancement automatique).
//
// La commande de lancement est lue dans %APPDATA%\OBSControl\launch.json, écrit par l'application.
// Elle n'est volontairement pas modifiable par WebSocket : un client distant ne doit pas pouvoir
// choisir un programme qu'OBS exécutera ensuite.
//
// Au démarrage d'OBS, les arguments de « startupArgs » s'ajoutent à ceux de « args » : l'application
// démarre alors discrètement dans la zone de notification, sans fenêtre au premier plan.
// Depuis le menu Outils, elle s'ouvre normalement.
#include "plugin.hpp"

#include <util/platform.h>

#include <windows.h>

#include <string>

namespace oc::companion {
namespace {

std::wstring toWide(const std::string &text)
{
	wchar_t *buffer = nullptr;
	const size_t length = os_utf8_to_wcs_ptr(text.c_str(), text.size(), &buffer);
	std::wstring result = buffer ? std::wstring(buffer, length) : std::wstring();
	bfree(buffer);
	return result;
}

// Échappement conforme aux règles de CommandLineToArgvW.
std::wstring quoteArgument(const std::wstring &argument)
{
	std::wstring quoted = L"\"";
	size_t backslashes = 0;
	for (const wchar_t c : argument) {
		if (c == L'\\') {
			backslashes++;
			continue;
		}
		if (c == L'"')
			quoted.append(backslashes * 2 + 1, L'\\');
		else
			quoted.append(backslashes, L'\\');
		backslashes = 0;
		quoted.push_back(c);
	}
	quoted.append(backslashes * 2, L'\\');
	quoted.push_back(L'"');
	return quoted;
}

// launch.json est rangé à côté de la configuration d'OBS : %APPDATA%\OBSControl pour une installation
// normale, config\OBSControl pour une copie portable. os_get_config_path ignore le mode portable : une
// copie portable (comme celle des tests) lancerait sinon l'application de l'installation normale.
std::string launchConfigPath()
{
	char *moduleConfig = obs_module_config_path("");
	std::string path = moduleConfig ? moduleConfig : "";
	bfree(moduleConfig);
	for (char &c : path) {
		if (c == '\\')
			c = '/';
	}
	const std::string suffix = "obs-studio/plugin_config/obs-control/";
	if (path.size() > suffix.size() && path.compare(path.size() - suffix.size(), suffix.size(), suffix) == 0)
		return path.substr(0, path.size() - suffix.size()) + "OBSControl/launch.json";

	char *fallback = os_get_config_path_ptr("OBSControl/launch.json");
	std::string result = fallback ? fallback : "";
	bfree(fallback);
	return result;
}

OBSDataAutoRelease readLaunchConfig()
{
	const std::string path = launchConfigPath();
	if (path.empty() || !os_file_exists(path.c_str()))
		return nullptr;
	return OBSDataAutoRelease(obs_data_create_from_json_file(path.c_str()));
}

void appendArguments(std::wstring &commandLine, obs_data_t *config, const char *name)
{
	OBSDataArrayAutoRelease args = obs_data_get_array(config, name);
	const size_t count = args ? obs_data_array_count(args) : 0;
	for (size_t i = 0; i < count; i++) {
		OBSDataAutoRelease entry = obs_data_array_item(args, i);
		commandLine += L" " + quoteArgument(toWide(obs_data_get_string(entry, "value")));
	}
}

bool launch(obs_data_t *config, bool atStartup)
{
	const std::string command = obs_data_get_string(config, "command");
	if (command.empty())
		return false;

	std::wstring commandLine = quoteArgument(toWide(command));
	appendArguments(commandLine, config, "args");
	if (atStartup)
		appendArguments(commandLine, config, "startupArgs");

	const std::string cwd = obs_data_get_string(config, "cwd");
	const std::wstring wideCommand = toWide(command);
	const std::wstring wideCwd = toWide(cwd);

	STARTUPINFOW startup = {};
	startup.cb = sizeof(startup);
	PROCESS_INFORMATION process = {};
	const BOOL created = CreateProcessW(wideCommand.c_str(), commandLine.data(), nullptr, nullptr, FALSE,
					    DETACHED_PROCESS, nullptr, cwd.empty() ? nullptr : wideCwd.c_str(),
					    &startup, &process);
	if (!created) {
		oc_log(LOG_WARNING, "impossible de lancer l'application (erreur %lu)", GetLastError());
		return false;
	}
	CloseHandle(process.hProcess);
	CloseHandle(process.hThread);
	return true;
}

void onToolsMenu(void *)
{
	OBSDataAutoRelease config = readLaunchConfig();
	if (config && launch(config, false))
		return;

	const std::wstring message = toWide(obs_module_text("Menu.NotConfigured"));
	const std::wstring title = toWide("OBSControl");
	MessageBoxW(static_cast<HWND>(obs_frontend_get_main_window_handle()), message.c_str(), title.c_str(),
		    MB_OK | MB_ICONINFORMATION);
}

} // namespace

void addToolsMenu()
{
	obs_frontend_add_tools_menu_item(obs_module_text("Menu.OpenApp"), onToolsMenu, nullptr);
}

void launchIfConfigured()
{
	OBSDataAutoRelease config = readLaunchConfig();
	if (config && obs_data_get_bool(config, "launchWithObs"))
		launch(config, true);
}

} // namespace oc::companion
