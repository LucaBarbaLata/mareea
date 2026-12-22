  // ---------- updates ----------
  // sonorad looks whether there is a newer Mareea (update.rs); Homebrew Channel, which the app needs
  // anyway, installs it. webOS ends the app while it is replaced, and it is opened again by hand.
  var UPDATE_AFTER = 20000;         // once the start's own reading is over
  var TOLD_KEY = 'mareea.update';   // the version told of last, so each is told of once
  var newer;                        // undefined until looked up, null when this is the newest
  function lookForUpdate() {
    if (!set.updates) return;
    ask('update').then(function (u) {
      newer = u.newer;
      if (view === 'settings' && category && category.about) drawCategory();
      if (!newer || localStorage.getItem(TOLD_KEY) === newer.version) return;
      localStorage.setItem(TOLD_KEY, newer.version);
      toast('Mareea ' + newer.version + ' is out. Update it in Settings, under About', 8000);
    }).catch(function (e) { report('ui: cannot look for an update: ' + e.message); });
  }

  function offerUpdate(trouble) {
    openWizard('update');
    wizardPage({
      title: 'Update to ' + newer.version + '?', trouble: typeof trouble === 'string' ? trouble : '',
      text: 'Homebrew Channel downloads and installs it. The music stops and Mareea closes. Open it again once the TV says it is installed. Your sign-in, lossless and settings stay.',
      buttons: [{ label: 'Update', run: installUpdate }, { label: 'Not now', run: closeWizard }], back: closeWizard
    });
  }
  var installing = null;   // Homebrew Channel's answers come for as long as this is kept
  function installUpdate() {
    function busy(text) { wizardPage({ title: 'Updating to ' + newer.version, busy: text }); }
    installing = luna('luna://org.webosbrew.hbchannel.service/install',
      { ipkUrl: newer.url, ipkHash: newer.sha256, id: APP_ID, subscribe: true }, function (reply, raw) {
        if (reply.returnValue === false) { installing = null; offerUpdate('It could not be installed: ' + (reply.errorText || raw)); }
        else if (reply.finished) wizardPage({   // seen only if webOS left this page running
          title: 'Mareea ' + newer.version + ' is installed', text: 'Close Mareea and open it again.',
          buttons: [{ label: 'Close', run: exitApp }], back: exitApp
        });
        else busy((reply.statusText || 'Working\u2026') + (reply.progress ? ' ' + Math.round(reply.progress) + '%' : ''));
      });
    if (installing) busy('Asking Homebrew Channel\u2026');
    else offerUpdate('Only the app on the TV can do this');
  }
