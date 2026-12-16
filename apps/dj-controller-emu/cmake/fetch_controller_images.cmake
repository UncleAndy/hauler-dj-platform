# Fetches controller pictures listed in the manifest into the build tree.
#
# The pictures are an input of the build, not a source file of the repository: the manifest
# names where they come from and the cache keeps them between builds. A download failure is
# a warning, not a failed build; the UI names the controller and says the picture is missing.
function(fetch_controller_images manifest image_dir out_files)
    file(MAKE_DIRECTORY "${image_dir}")
    set(downloaded)
    set(skipped 0)
    if (NOT EXISTS "${manifest}")
        message(WARNING "controller images: manifest not found: ${manifest}")
        set(${out_files} "" PARENT_SCOPE)
        return()
    endif ()

    file(STRINGS "${manifest}" lines)
    foreach (line IN LISTS lines)
        string(STRIP "${line}" line)
        if (line STREQUAL "" OR line MATCHES "^#")
            continue()
        endif ()
        string(FIND "${line}" "|" bar)
        if (bar EQUAL -1)
            message(WARNING "controller images: bad manifest line: ${line}")
            continue()
        endif ()
        string(SUBSTRING "${line}" 0 ${bar} file_name)
        math(EXPR url_start "${bar} + 1")
        string(SUBSTRING "${line}" ${url_start} -1 url)
        string(STRIP "${file_name}" file_name)
        string(STRIP "${url}" url)
        set(target "${image_dir}/${file_name}")

        if (NOT EXISTS "${target}")
            file(DOWNLOAD "${url}" "${target}"
                STATUS status
                LOG log
                TIMEOUT 25
                INACTIVITY_TIMEOUT 15)
            list(GET status 0 status_code)
            if (NOT status_code EQUAL 0)
                file(REMOVE "${target}")
                message(WARNING "controller images: ${file_name} not fetched (${status}); "
                        "the emulator will show a placeholder for controllers needing it")
                continue()
            endif ()
            message(STATUS "controller images: fetched ${file_name}")
        endif ()
        list(APPEND downloaded "${target}")
    endforeach ()

    list(LENGTH downloaded count)
    message(STATUS "controller images: ${count} picture(s) in ${image_dir}")
    set(${out_files} "${downloaded}" PARENT_SCOPE)
endfunction()
