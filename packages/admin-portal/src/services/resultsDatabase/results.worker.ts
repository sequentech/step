// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {createResultsReader, Question} from "./resultsReader"

const answer = createResultsReader()

self.onmessage = async ({data}: MessageEvent<Question>) => {
    self.postMessage(await answer(data))
}
