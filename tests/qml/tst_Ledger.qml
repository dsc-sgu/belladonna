import QtQuick
import QtTest
import "../../qml" as Belladona

Item {
    width: 900
    height: 630

    QtObject {
        id: app
        property int reconciled: 0
        signal reply(string request, var data, string error)

        function command(request, action, args) {
            Qt.callLater(() => {
                if (action === "ledger_books")
                    reply(request, [{id:"book", name:"Дом"}], "")
                else if (action === "ledger_state")
                    reply(request, {
                        accounts:[{id:"cash", name:"Банк"}],
                        bank_entries:[],
                        journal:[{id:"tx", description:"Покупка", accounting_date:"2026-03-28", postings:[]}]
                    }, "")
                else if (action === "ledger_sources")
                    reply(request, [{
                        posting_id:"posting", reconciled_at:reconciled || null,
                        entry:{id:"row", accounting_date:"2026-03-28", signed_amount_minor:-25000}
                    }], "")
                else if (action === "ledger_reconcile") {
                    if (args.book === "book" && args.posting === "posting" && args.entry === "row")
                        ++reconciled
                    reply(request, null, "")
                }
            })
        }
    }

    Belladona.LedgerPage { id: page; desktop: app; anchors.fill: parent }

    TestCase {
        name: "Книга"
        when: windowShown

        function test_reconciles_source_and_retains_selected_transaction() {
            tryVerify(() => page.journal.length === 1)
            page.openTransaction(page.journal[0])
            tryVerify(() => page.sources.length === 1)
            page.reconcile(page.sources[0])
            tryCompare(app, "reconciled", 1)
            tryVerify(() => page.sources[0].reconciled_at === 1)
            compare(page.transactionId, "tx")
        }
    }
}
