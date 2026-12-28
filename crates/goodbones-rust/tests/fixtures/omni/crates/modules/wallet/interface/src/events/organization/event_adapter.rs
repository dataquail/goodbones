use wallet_imports::organization_access_domain_events;

pub fn on_organization_created() -> &'static str {
    organization_access_domain_events::NAME
}
