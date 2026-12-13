// OBSControl : chiffrement des clés de stream au repos (DPAPI Windows).
#include "plugin.hpp"

#include <windows.h>
#include <wincrypt.h>

#include <vector>

namespace oc::secure {

std::string protect(const std::string &plain)
{
	if (plain.empty())
		return "";

	DATA_BLOB input{static_cast<DWORD>(plain.size()), reinterpret_cast<BYTE *>(const_cast<char *>(plain.data()))};
	DATA_BLOB output{};
	if (!CryptProtectData(&input, L"OBSControl", nullptr, nullptr, nullptr, CRYPTPROTECT_UI_FORBIDDEN, &output))
		throw Error("Impossible de chiffrer la clé de stream (DPAPI).");

	DWORD length = 0;
	CryptBinaryToStringA(output.pbData, output.cbData, CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, nullptr, &length);
	std::string encoded(length, '\0');
	CryptBinaryToStringA(output.pbData, output.cbData, CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, encoded.data(),
			     &length);
	encoded.resize(length);
	LocalFree(output.pbData);
	return encoded;
}

std::string unprotect(const std::string &protectedValue)
{
	if (protectedValue.empty())
		return "";

	DWORD length = 0;
	if (!CryptStringToBinaryA(protectedValue.c_str(), 0, CRYPT_STRING_BASE64, nullptr, &length, nullptr, nullptr))
		throw Error("Clé de stream enregistrée illisible : saisis-la à nouveau.");
	std::vector<BYTE> bytes(length);
	CryptStringToBinaryA(protectedValue.c_str(), 0, CRYPT_STRING_BASE64, bytes.data(), &length, nullptr, nullptr);

	DATA_BLOB input{length, bytes.data()};
	DATA_BLOB output{};
	if (!CryptUnprotectData(&input, nullptr, nullptr, nullptr, nullptr, CRYPTPROTECT_UI_FORBIDDEN, &output))
		throw Error("Clé de stream indéchiffrable (autre session Windows ?) : saisis-la à nouveau.");

	std::string plain(reinterpret_cast<char *>(output.pbData), output.cbData);
	SecureZeroMemory(output.pbData, output.cbData);
	LocalFree(output.pbData);
	return plain;
}

} // namespace oc::secure
