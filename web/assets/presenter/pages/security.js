/* ============================================================
   RSPanel presenter: security & access overview controller.
   ============================================================ */

/* ---------- security ---------- */
registerView('/security', {
  title: 'Security',
  subtitle: 'Ports, SSH hardening, Fail2Ban, firewall events and access logs',
  async render(root) {
    root.innerHTML = securityPageHtml();

    let tab = 'overview';
    let data = null;

    const renderTabs = () => {
      $('#sec-tabs').innerHTML = securityTabsHtml(tab);
      $$('#sec-tabs [data-tab]').forEach((b) => {
        b.onclick = async () => {
          tab = b.dataset.tab;
          renderTabs();
          await loadTab(true);
        };
      });
    };

    const HINTS = {
      overview: 'Posture checks from the live firewall, SSH and listeners.',
      ports: 'Everything currently listening, including loopback-only services.',
      ssh: 'Effective sshd settings and hardening review.',
      fail2ban: 'Jail state from fail2ban-client, refreshed on demand.',
      access: 'Recent web requests from site access logs, top sources and paths.',
      connections: 'Live established TCP connections grouped by local port and peer.',
      'ssh-attempts': 'Failed and accepted SSH logins from the auth log.',
      ufw: 'Recent firewall allow/block decisions from the UFW log.',
      accounts: 'Local accounts with login shells.',
    };

    const loadTab = async (showLoading = false) => {
      if (showLoading) $('#sec-body').innerHTML = loadingBlock();
      try {
        let html = '';
        if (tab === 'overview') {
          data = await GET('/api/security/overview');
          html = securityOverviewHtml(data);
          $('#sec-summary').textContent = `${data.score}/${data.score_max} checks passed · ${data.open_ports} listeners (${data.public_ports} public)`;
          $('#sec-hint').textContent = HINTS.overview;
        } else if (tab === 'ports') {
          const d = await GET('/api/security/ports');
          html = securityPortsHtml(d);
          $('#sec-hint').textContent = HINTS.ports;
        } else if (tab === 'ssh') {
          const d = await GET('/api/security/ssh');
          html = securitySshHtml(d);
          $('#sec-hint').textContent = HINTS.ssh;
        } else if (tab === 'fail2ban') {
          const d = await GET('/api/security/fail2ban');
          html = securityFail2banHtml(d);
          $('#sec-hint').textContent = HINTS.fail2ban;
        } else if (tab === 'access') {
          const d = await GET('/api/security/access?limit=60');
          html = securityAccessHtml(d);
          $('#sec-hint').textContent = HINTS.access;
        } else if (tab === 'connections') {
          const d = await GET('/api/security/connections?limit=20');
          html = securityConnectionsHtml(d);
          $('#sec-hint').textContent = HINTS.connections;
        } else if (tab === 'ssh-attempts') {
          const d = await GET('/api/security/ssh-attempts?limit=60');
          html = securitySshAttemptsHtml(d);
          $('#sec-hint').textContent = HINTS['ssh-attempts'];
        } else if (tab === 'ufw') {
          const d = await GET('/api/security/firewall-events?limit=60');
          html = securityFirewallEventsHtml(d);
          $('#sec-hint').textContent = HINTS.ufw;
        } else if (tab === 'accounts') {
          const d = await GET('/api/security/accounts');
          html = securityAccountsHtml(d);
          $('#sec-hint').textContent = HINTS.accounts;
        }
        $('#sec-body').innerHTML = html;
      } catch (e) {
        $('#sec-body').innerHTML = errorBlock(e.message);
      }
    };

    $('#sec-refresh').onclick = () => loadTab(true);
    renderTabs();
    await loadTab();
  },
});
