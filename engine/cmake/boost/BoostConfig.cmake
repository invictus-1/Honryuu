# Libtorrent only needs Boost's headers. Boost's source download has no
# ready-made CMake package, so this tiny one points at the headers.
# HONRYUU_BOOST_INCLUDE is set by engine/CMakeLists.txt.
set(Boost_FOUND TRUE)
set(Boost_VERSION 1.92.0)
set(Boost_VERSION_STRING 1.92.0)
set(Boost_MAJOR_VERSION 1)
set(Boost_MINOR_VERSION 92)
set(Boost_SUBMINOR_VERSION 0)
set(Boost_INCLUDE_DIRS "${HONRYUU_BOOST_INCLUDE}")
if(NOT TARGET Boost::headers)
	add_library(Boost::headers INTERFACE IMPORTED)
	set_target_properties(Boost::headers PROPERTIES
		INTERFACE_INCLUDE_DIRECTORIES "${HONRYUU_BOOST_INCLUDE}"
		INTERFACE_COMPILE_DEFINITIONS "BOOST_ALL_NO_LIB")
endif()
